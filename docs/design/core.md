# Core design

sabnzbd's engine is ~10k lines of threads sharing mutable objects (`NzbObject`, `NzbFile`,
`Article`) guarded by RLocks, with try-lists mutated from the downloader, decoder, assembler
and queue. fenzbd replaces it with **one owner per piece of state** and message passing.

```
             ┌──────────────── fenzbd-engine ─────────────────┐
 API ──cmd──►│ Engine actor: Queue + Dispatcher + job state   │──snapshot (watch)──► API/UI
 services ──►│   ingest (nzb → Job), dupes, cat/pp resolution │──events (broadcast)─► notify/rss
             └──┬──────────────────▲───────────────┬──────────┘
      WorkRequest│        Outcome   │               │ PostJob
             ┌──▼──────────────────┴──┐       ┌────▼────────────────┐
             │ fenzbd-downloader      │       │ fenzbd-postproc     │
             │  ServerPool → conn     │       │  verify → repair →  │
             │  tasks: BODY, yEnc,    │       │  unpack → deobf →   │
             │  CRC, → Assembler      │       │  sort → script →    │
             │  (pwrite at offsets)   │       │  cleanup → report   │
             └────────────────────────┘       └─────────────────────┘
```

## Crates

- **fenzbd-core**: shared vocabulary only: ids, `Priority`/`PostProcessing`/`JobStatus` (re-exported
  from `fenzbd-store::model`), `ServerId`, the article/work types exchanged between engine and
  downloader, `PostJob`/`PostOutcome` exchanged with postproc, `Event` enum, `Clock` trait.
  No IO. Written by the lead.
- **fenzbd-downloader**: owns NNTP connections. Input: a `WorkSource` (the engine's dispatcher
  handle). Output: `ArticleOutcome`s (to the engine) + decoded bytes (to its internal Assembler).
- **fenzbd-postproc**: runs the pipeline for one `PostJob`, returns `PostOutcome` with stage log.
  Pure w.r.t. queue state; touches only the job's directories.
- **fenzbd-engine**: the actor. Queue ordering, dispatch rules (server priority/try-sets),
  hopeless detection, par2-on-demand, ingest, persistence via `fenzbd-store`, bpsmeter,
  pause/speed/quota, history writes, wiring downloader + postproc.

## Key rules (redesigned)

### Dispatch (replaces TryList + fetcher_priority dance)
Per article: `tried: ServerSet` (bitset over server indices, ≤ 64 servers... use `SmallBitSet`
with u128 / Vec fallback), `in_flight: Option<ServerIdx>`, `attempts_on_current: u8`.
An article is **eligible** for server `s` iff: not in flight, `s ∉ tried`, and every *active*
server with a strictly better priority (lower number) is in `tried`. This is exactly sabnzbd's
effective behaviour (A:166-195) without per-file/per-job try-lists. Per-job / per-file
"nothing for this server" caching is an optimisation inside the dispatcher (generation counters),
not shared mutable state.
Article fails on a server (430, retention, CRC-bad after `max_art_tries`) → add to `tried`;
if no active server remains untried → article **missing** → counted, file/job bookkeeping.
Connection errors → article back to pool without marking tried (bounded retries per sabnzbd).

### Serving order
Jobs in queue order, eligibility: (not globally paused ∧ status ∉ {Paused, Grabbing} ∧
propagation passed) ∨ priority = Force. Within a job: first articles of every file (to learn
names/16k hashes) then files in sort order, articles in part order; postponed par2 volumes are
excluded until `par2-on-demand` promotes them. `top_only` respected.

### Assembly
Decoded parts are written with positional writes at `ypart.begin - 1` into
`<job_dir>/__ADMIN__/<file_index>.part` (sparse). When the engine sees a file complete it decides
the final name (par2 16k-hash match > non-obfuscated yEnc name > subject name, sanitised and
de-collided) and renames it into `<job_dir>`. Names never race with open handles. No in-order cache. The downloader's assembler reports per-file written ranges; the
engine decides file completion from article bookkeeping. A bounded in-flight byte budget
(`article_cache_limit`) provides backpressure.

### Persistence
Engine writes to the store from a dedicated blocking writer task fed by a channel; article
completions are batched (flush every 500 ms or 1000 updates). On restart, articles not marked
done are re-fetched (written data may be overwritten — idempotent positional writes).

### Snapshots and events
Engine publishes `Arc<QueueSnapshot>` on a `watch` channel (on change, max 4 Hz) — the API's
`queue` mode reads the snapshot without touching the actor. `broadcast::Sender<Event>` for
JobAdded / JobFinished{status} / DiskFull / QueueEmpty / Warning etc., used by notifications
and the scheduler.

## Interfaces (fenzbd-core)

See crates/fenzbd-core/src — the code is the contract. Summary:

```rust
pub struct ArticleRequest { pub key: ArticleKey, pub message_id: MessageId, pub bytes: u32,
                            pub file: FileTarget /* path, known size */, pub job: NzoId }
pub enum ArticleResult { Decoded { decoded_bytes: u32, crc_ok: bool, yenc_name: Option<String>,
                         file_size: Option<u64>, first_16k_md5: Option<[u8;16]> },
                         NotFound, Damaged, ConnectionFailed, ... }
pub struct ArticleOutcome { pub key: ArticleKey, pub server: ServerIdx, pub result: ArticleResult,
                            pub wire_bytes: u64 }

#[async_trait-free] pub trait WorkSource: Send + Sync + 'static {
    /// Up to `max` articles this server may fetch now; empty = nothing eligible.
    fn next_batch(&self, server: ServerIdx, max: usize) -> impl Future<Output=Vec<ArticleRequest>> + Send;
    fn report(&self, outcomes: Vec<ArticleOutcome>);   // non-blocking (mpsc)
    fn wait_for_work(&self) -> impl Future<Output=()> + Send; // resolves when queue/pause state changes
}
```
