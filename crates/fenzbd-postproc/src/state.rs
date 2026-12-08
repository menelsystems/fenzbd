//! Shared pipeline state: stage log, progress reporting and cancellation.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fenzbd_core::post::{PostProgress, Stage, stage};
use fenzbd_core::{JobStatus, NzoId};
use tokio::sync::mpsc;

/// History stage for deobfuscation (not among the core constants).
pub(crate) const DEOBFUSCATE: &str = "Deobfuscate";

/// Raised when the job was cancelled; unwinds to [`crate::pipeline::run`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Aborted;

/// Result of a step that can be cancelled.
pub(crate) type Flow<T = ()> = Result<T, Aborted>;

/// The history stage log, in insertion order until [`Stages::finish`] sorts it.
#[derive(Debug, Default)]
pub(crate) struct Stages(Vec<Stage>);

impl Stages {
    fn slot(&mut self, name: &str) -> &mut Stage {
        if let Some(i) = self.0.iter().position(|s| s.name == name) {
            return &mut self.0[i];
        }
        self.0.push(Stage {
            name: name.to_owned(),
            actions: Vec::new(),
        });
        let last = self.0.len() - 1;
        &mut self.0[last]
    }

    /// Append `line` to `name`.
    pub(crate) fn add(&mut self, name: &str, line: impl Into<String>) {
        self.slot(name).actions.push(line.into());
    }

    /// Append `[set] line`.
    pub(crate) fn add_set(&mut self, name: &str, set: &str, line: &str) {
        self.add(name, format!("[{set}] {line}"));
    }

    /// Replace the lines of `name` with `line`.
    pub(crate) fn replace(&mut self, name: &str, line: impl Into<String>) {
        self.slot(name).actions = vec![line.into()];
    }

    /// Order like sabnzbd (`STAGES`) and hand over.
    pub(crate) fn finish(mut self) -> Vec<Stage> {
        fn rank(name: &str) -> u8 {
            match name {
                "RSS" => 0,
                stage::SOURCE => 1,
                stage::DOWNLOAD => 2,
                stage::SERVERS => 3,
                stage::REPAIR => 4,
                stage::FILEJOIN => 5,
                stage::UNPACK => 6,
                DEOBFUSCATE => 7,
                stage::SCRIPT => 8,
                _ => 100,
            }
        }
        self.0.retain(|s| !s.actions.is_empty());
        self.0.sort_by_key(|s| rank(&s.name));
        self.0
    }
}

/// Sends [`PostProgress`] updates and answers "was I cancelled?". Cheap to clone and usable from
/// several threads (par2 verification reports from a thread pool).
#[derive(Clone)]
pub(crate) struct Reporter {
    inner: Arc<ReporterInner>,
}

struct ReporterInner {
    tx: mpsc::Sender<PostProgress>,
    nzo_id: NzoId,
    cancel: Arc<AtomicBool>,
    last: Mutex<String>,
}

impl std::fmt::Debug for Reporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reporter(..)")
    }
}

impl Reporter {
    pub(crate) fn new(
        tx: mpsc::Sender<PostProgress>,
        nzo_id: NzoId,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            inner: Arc::new(ReporterInner {
                tx,
                nzo_id,
                cancel,
                last: Mutex::new(String::new()),
            }),
        }
    }

    /// Whether the job was cancelled.
    pub(crate) fn is_cancelled(&self) -> bool {
        self.inner.cancel.load(Ordering::Relaxed)
    }

    /// The shared cancel flag (for APIs that take one).
    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.inner.cancel)
    }

    /// `Err(Aborted)` when cancelled.
    pub(crate) fn check(&self) -> Flow {
        if self.is_cancelled() {
            Err(Aborted)
        } else {
            Ok(())
        }
    }

    /// Publish a progress update. Identical consecutive lines and a full or closed channel are
    /// dropped: progress is best-effort.
    pub(crate) fn emit(
        &self,
        status: JobStatus,
        action_line: impl Into<String>,
        progress: Option<f32>,
    ) {
        let action_line = action_line.into();
        {
            let Ok(mut last) = self.inner.last.lock() else {
                return;
            };
            if *last == action_line {
                return;
            }
            last.clone_from(&action_line);
        }
        let _ = self.inner.tx.try_send(PostProgress {
            nzo_id: self.inner.nzo_id.clone(),
            status,
            action_line,
            progress,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_order_and_unique() {
        let mut s = Stages::default();
        s.add(stage::SCRIPT, "b");
        s.add(stage::DOWNLOAD, "a");
        s.add_set(stage::REPAIR, "set", "ok");
        s.replace(stage::DOWNLOAD, "z");
        s.add("Empty", "x");
        let out = s.finish();
        let names: Vec<_> = out.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Download", "Repair", "Script", "Empty"]);
        assert_eq!(out[0].actions, ["z"]);
        assert_eq!(out[1].actions, ["[set] ok"]);
        assert_eq!(out[2].actions, ["b"]);
    }

    #[tokio::test]
    async fn reporter_dedupes() {
        let (tx, mut rx) = mpsc::channel(8);
        let r = Reporter::new(tx, NzoId::new("x"), Arc::new(AtomicBool::new(false)));
        r.emit(JobStatus::Repairing, "Repairing 1%", Some(0.01));
        r.emit(JobStatus::Repairing, "Repairing 1%", Some(0.01));
        r.emit(JobStatus::Repairing, "Repairing 2%", Some(0.02));
        assert_eq!(
            rx.recv().await.map(|p| p.action_line),
            Some("Repairing 1%".into())
        );
        assert_eq!(
            rx.recv().await.map(|p| p.action_line),
            Some("Repairing 2%".into())
        );
        assert!(rx.try_recv().is_err());
    }
}
