//! Batches outcomes before handing them to the engine.

use std::sync::Arc;
use std::time::Duration;

use fenzbd_core::work::{ArticleOutcome, WorkSource};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const MAX_BATCH: usize = 100;

/// Collects outcomes from `rx` and calls [`WorkSource::report`] with batches: a batch is
/// flushed once it holds 100 outcomes or `interval` after its first outcome, whichever
/// comes first. When `close` fires (all producers are done) the remainder is drained
/// and the task ends.
pub(crate) async fn run<W: WorkSource>(
    work: Arc<W>,
    mut rx: mpsc::UnboundedReceiver<ArticleOutcome>,
    interval: Duration,
    close: CancellationToken,
) {
    let mut buf: Vec<ArticleOutcome> = Vec::with_capacity(MAX_BATCH);
    loop {
        let first = tokio::select! {
            biased;
            n = rx.recv_many(&mut buf, MAX_BATCH) => n,
            () = close.cancelled() => {
                while let Ok(o) = rx.try_recv() {
                    buf.push(o);
                    if buf.len() >= MAX_BATCH {
                        work.report(std::mem::take(&mut buf));
                    }
                }
                if !buf.is_empty() {
                    work.report(std::mem::take(&mut buf));
                }
                return;
            }
        };
        if first == 0 {
            return;
        }
        let deadline = Instant::now() + interval;
        while buf.len() < MAX_BATCH {
            let room = MAX_BATCH - buf.len();
            tokio::select! {
                () = tokio::time::sleep_until(deadline) => break,
                n = rx.recv_many(&mut buf, room) => {
                    if n == 0 {
                        break;
                    }
                }
            }
        }
        work.report(std::mem::take(&mut buf));
    }
}
