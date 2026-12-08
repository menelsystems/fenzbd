//! [`QueueControl`] over the engine: what the scheduler, URL grabber, watched folder and RSS
//! reader may do to the queue.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use async_trait::async_trait;
use bytes::Bytes;
use fenzbd_core::{JobStatus, NzoId, Priority};
use fenzbd_engine::{AddError, AddOptions, EngineError, SpeedLimit};
use fenzbd_services::{
    AddRequest, ControlError, FetchedNzb, HistoryRemoval, Housekeeping, JobOptions, PendingUrl,
    QueueControl, UrlJobState,
};
use fenzbd_store::{PurgeScope, Retention};

use crate::app::{Core, ExitReason};

/// The services' view of the engine. Holds the core weakly: services are owned by the core.
pub(crate) struct ServicesControl {
    core: Weak<Core>,
}

impl ServicesControl {
    pub(crate) fn new(core: &Arc<Core>) -> Self {
        Self {
            core: Arc::downgrade(core),
        }
    }

    fn core(&self) -> Option<Arc<Core>> {
        self.core.upgrade()
    }
}

/// Engine add options from the services' job options.
pub(crate) fn add_options(
    o: &JobOptions,
    url: Option<String>,
    nzo_id: Option<NzoId>,
) -> AddOptions {
    AddOptions {
        name: o.nzbname.clone(),
        password: o.password.clone(),
        category: o.cat.clone(),
        pp: o.pp,
        script: o.script.clone(),
        priority: o.priority.unwrap_or(Priority::Default),
        url,
        nzo_id,
        skip_dupe_check: !o.dup_check,
    }
}

fn map_add_error(e: AddError, filename: &str) -> ControlError {
    match e {
        AddError::NoFiles(_) => {
            if filename.is_empty() {
                ControlError::NoFiles
            } else {
                ControlError::Failed(format!("Empty NZB file {filename}"))
            }
        }
        AddError::Duplicate(_) | AddError::PreQueueRejected => ControlError::Rejected,
        AddError::Io(e) => ControlError::Retry(e.to_string()),
        AddError::Stopped => ControlError::Unavailable("engine stopped".into()),
        other => ControlError::Failed(other.to_string()),
    }
}

fn map_engine_error(e: EngineError, filename: &str) -> ControlError {
    match e {
        EngineError::Add(a) => map_add_error(a, filename),
        EngineError::Stopped => ControlError::Unavailable("engine stopped".into()),
        other => ControlError::Failed(other.to_string()),
    }
}

/// History retention rule from `history_retention_option` / `_number`.
pub(crate) fn retention(option: &str, number: i64) -> Retention {
    let n = u32::try_from(number.max(1)).unwrap_or(1);
    match option.trim() {
        "number-archive" => Retention::Number {
            keep: n,
            archive: true,
        },
        "number-delete" => Retention::Number {
            keep: n,
            archive: false,
        },
        "days-archive" => Retention::Days {
            days: n,
            archive: true,
        },
        "days-delete" => Retention::Days {
            days: n,
            archive: false,
        },
        "all-archive" => Retention::AllCompleted { archive: true },
        "all-delete" => Retention::AllCompleted { archive: false },
        _ => Retention::KeepAll,
    }
}

#[async_trait]
impl QueueControl for ServicesControl {
    async fn add_nzb(&self, data: Bytes, req: AddRequest) -> Result<Vec<NzoId>, ControlError> {
        let core = self
            .core()
            .ok_or(ControlError::Unavailable("stopping".into()))?;
        if let Some(id) = &req.replaces {
            return core
                .engine
                .fulfil_url(id, data.to_vec(), req.filename.clone())
                .await
                .map_err(|e| map_engine_error(e, &req.filename));
        }
        let opts = add_options(&req.options, req.url.clone(), None);
        core.engine
            .add_nzb(data.to_vec(), req.filename.clone(), opts)
            .await
            .map_err(|e| map_add_error(e, &req.filename))
    }

    async fn add_url_placeholder(
        &self,
        url: &str,
        options: JobOptions,
    ) -> Result<NzoId, ControlError> {
        let core = self
            .core()
            .ok_or(ControlError::Unavailable("stopping".into()))?;
        core.engine
            .add_url_placeholder(url, add_options(&options, Some(url.to_owned()), None))
            .await
            .map_err(|e| map_engine_error(e, ""))
    }

    async fn pending_url_jobs(&self) -> Vec<PendingUrl> {
        let Some(core) = self.core() else {
            return Vec::new();
        };
        let snap = core.engine.snapshot().borrow().clone();
        snap.slots
            .iter()
            .filter(|s| s.status == JobStatus::Grabbing)
            .filter_map(|s| {
                Some(PendingUrl {
                    id: s.nzo_id.clone(),
                    url: s.url.clone()?,
                    options: JobOptions {
                        cat: Some(s.category.clone()).filter(|c| c != "*"),
                        pp: Some(s.pp),
                        script: s.script.clone(),
                        priority: Some(s.priority),
                        password: Some(s.password.clone()).filter(|p| !p.is_empty()),
                        ..JobOptions::default()
                    },
                })
            })
            .collect()
    }

    async fn url_job_state(&self, id: &NzoId) -> UrlJobState {
        let Some(core) = self.core() else {
            return UrlJobState::Gone;
        };
        let snap = core.engine.snapshot().borrow().clone();
        match snap.slots.iter().find(|s| &s.nzo_id == id) {
            None => UrlJobState::Gone,
            Some(s) if s.status == JobStatus::Paused || s.priority == Priority::Paused => {
                UrlJobState::Paused
            }
            Some(_) => UrlJobState::Active,
        }
    }

    async fn fulfil_url_job(
        &self,
        id: &NzoId,
        nzb: FetchedNzb,
    ) -> Result<Vec<NzoId>, ControlError> {
        let core = self
            .core()
            .ok_or(ControlError::Unavailable("stopping".into()))?;
        core.engine
            .fulfil_url(id, nzb.data.to_vec(), nzb.filename.clone())
            .await
            .map_err(|e| map_engine_error(e, &nzb.filename))
    }

    async fn fail_url_job(&self, id: &NzoId, reason: &str) {
        if let Some(core) = self.core() {
            let msg = format!("URL Fetching failed; {reason}");
            let _ = core.engine.fail_url(id, msg).await;
            core.bump_history();
        }
    }

    async fn pause(&self) {
        if let Some(core) = self.core() {
            let _ = core.engine.pause().await;
        }
    }

    async fn pause_all(&self) {
        if let Some(core) = self.core() {
            core.paused_all.store(true, Ordering::Relaxed);
            let _ = core.engine.pause().await;
            let _ = core.engine.pause_pp(true).await;
        }
    }

    async fn resume(&self) {
        if let Some(core) = self.core() {
            let was_all = core.paused_all.swap(false, Ordering::Relaxed);
            let _ = core.engine.resume().await;
            if was_all {
                let _ = core.engine.pause_pp(false).await;
            }
        }
    }

    async fn is_paused_all(&self) -> bool {
        self.core()
            .is_some_and(|c| c.paused_all.load(Ordering::Relaxed))
    }

    async fn pause_post(&self) {
        if let Some(core) = self.core() {
            let _ = core.engine.pause_pp(true).await;
        }
    }

    async fn resume_post(&self) {
        if let Some(core) = self.core() {
            let _ = core.engine.pause_pp(false).await;
        }
    }

    async fn pause_priority(&self, priority: Priority) {
        if let Some(core) = self.core() {
            let _ = core.engine.pause_priority(priority, true).await;
        }
    }

    async fn resume_priority(&self, priority: Priority) {
        if let Some(core) = self.core() {
            let _ = core.engine.pause_priority(priority, false).await;
        }
    }

    async fn pause_category(&self, category: &str) {
        if let Some(core) = self.core() {
            let _ = core.engine.pause_category(category, true).await;
        }
    }

    async fn resume_category(&self, category: &str) {
        if let Some(core) = self.core() {
            let _ = core.engine.pause_category(category, false).await;
        }
    }

    async fn set_speed_limit(&self, value: &str) {
        if let Some(core) = self.core()
            && let Some(limit) = SpeedLimit::parse(value)
        {
            let _ = core.engine.set_speed_limit(limit).await;
        }
    }

    async fn set_server_enabled(&self, name: &str, enabled: bool) {
        if let Some(core) = self.core() {
            let r = core.config.update_unlocked(|cfg| {
                if let Some(s) = cfg
                    .servers
                    .iter_mut()
                    .find(|s| s.name.eq_ignore_ascii_case(name))
                {
                    s.enable = enabled;
                }
                Ok(())
            });
            if let Err(e) = r {
                tracing::warn!("Cannot change server {name}: {e}");
            }
        }
    }

    async fn set_quota_enabled(&self, enabled: bool) {
        // The engine applies the configured quota; schedule switches are logged only.
        tracing::info!("Quota enforcement {}", if enabled { "on" } else { "off" });
    }

    async fn scan_folder(&self) {
        if let Some(s) = self.core().as_deref().and_then(|c| c.services()) {
            s.dirscan.trigger();
        }
    }

    async fn rss_now(&self) {
        if let Some(s) = self.core().as_deref().and_then(|c| c.services()) {
            s.rss.run_now(None);
        }
    }

    async fn create_backup(&self) {
        if let Some(core) = self.core() {
            match crate::backend::create_backup(&core) {
                Ok(p) => tracing::info!("Configuration backup written to {}", p.display()),
                Err(e) => tracing::warn!("Configuration backup failed: {e}"),
            }
        }
    }

    async fn remove_history(&self, which: HistoryRemoval) {
        let Some(core) = self.core() else {
            return;
        };
        let store = core.store.clone();
        let paths = tokio::task::spawn_blocking(move || match which {
            HistoryRemoval::Failed => store.history_purge_failed(None, false).unwrap_or_default(),
            HistoryRemoval::Completed => {
                let _ = store.history_purge(PurgeScope::Completed, None, false);
                Vec::new()
            }
        })
        .await
        .unwrap_or_default();
        for p in paths {
            let _ = tokio::fs::remove_dir_all(p).await;
        }
        core.bump_history();
    }

    async fn housekeeping(&self, task: Housekeeping) {
        let Some(core) = self.core() else {
            return;
        };
        if task == Housekeeping::HistoryPurge {
            let cfg = core.config.get();
            let rule = retention(
                &cfg.misc.history_retention_option,
                cfg.misc.history_retention_number,
            );
            let store = core.store.clone();
            let now = chrono::Utc::now().timestamp();
            let _ =
                tokio::task::spawn_blocking(move || store.history_apply_retention(rule, now)).await;
            core.bump_history();
        }
    }

    async fn shutdown(&self) {
        if let Some(core) = self.core() {
            core.request_exit(ExitReason::Shutdown);
        }
    }

    async fn restart(&self) {
        if let Some(core) = self.core() {
            core.request_exit(ExitReason::Restart { repair: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_options() {
        assert_eq!(retention("all", 0), Retention::KeepAll);
        assert_eq!(
            retention("number-delete", 5),
            Retention::Number {
                keep: 5,
                archive: false
            }
        );
        assert_eq!(
            retention("days-archive", 0),
            Retention::Days {
                days: 1,
                archive: true
            }
        );
    }
}
