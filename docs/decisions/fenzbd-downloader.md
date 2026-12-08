# fenzbd-downloader: deliberate divergences

- **Connect/login failure — the batch already fetched from `next_batch` is reported `Cancelled`, not `ConnectionFailed`.** No request was sent, so the articles are not at fault and must not burn the engine's retry budget. `ConnectionFailed` is reserved for failures after requests were written.
- **Connections are opened lazily, only when `next_batch` returns work.** sabnzbd connects whenever the queue is non-empty; the `WorkSource` contract has no "peek", so the connection task takes a batch first. Idle connections are closed after `idle_disconnect` (default 60 s).
- **Too many connections — only new connection attempts for that server are paused for 10 minutes; established connections keep working and no `ServerEvent` is sent** (optional servers are deactivated, as sabnzbd's `block or (penalty and optional)` does). Matches the sabnzbd matrix, step 1.
- **Required server login failure — `RequiredServerDown{resume_after: 5 min}` and new connections wait 5 minutes; the server is never reported inactive.**
- **`ServerEvent::Active` is only emitted after an `Inactive`/`RequiredServerDown`/connection-limit episode** (first successful login afterwards); the engine assumes servers are active at start.
- **Bad-connection counter (`bad_cons`) — counted per transport failure, reset on every article answered by the server; optional servers with `bad_cons / connections > 0.3` are deactivated for 10 minutes.** Same rule as sabnzbd, evaluated per failure instead of in the main loop.
- **Reconnect backoff — `reconnect_delay` (default 5 s) doubling per consecutive failure, capped at 60 s.** sabnzbd waits the full server timeout after an error and 5 s otherwise.
- **UU-encoded articles are reported `Undecodable`.** UU parts carry no offsets, so they cannot be written positionally; sabnzbd appends them in order. yEnc is what the Usenet binaries world uses.
- **Parts whose `=ypart` range ends beyond the `=ybegin size` are `Undecodable`** (sabnzbd discards them too) instead of being written and extending the file.
- **`crc_ok` is true when the CRC matched, or when the article carried no CRC but showed no damage.** `Written{crc_ok:false}` means "mismatch or visibly damaged (e.g. truncated)"; the data is written anyway so par2 can repair.
- **`ArticleOutcome::wire_bytes` is the received body size** of the article (zero for `NotFound`/`Exists`/failures). Pipelined reads make per-article socket accounting meaningless; exact per-server totals come from `server_stats()` (counted at every socket read).
- **Speed limit — one token bucket shared by all connections of all servers, applied after each socket read** (via `fenzbd_nntp::RateLimiter`, 50 ms burst credit) instead of sabnzbd's 10 ms polling loop against `BPSMeter`.
- **Backpressure — a byte-budget semaphore (`write_budget_bytes`) on decoded bytes queued for writing**, instead of the assembler-delay formula. A connection waits when the disk is behind.
- **`bind_ip` is currently ignored** (the NNTP client has no bind option); a warning is logged when it is set.
- **`Written` is reported only after the positional write returned** (data in the page cache). Durability is the engine's call via `close_file` (flush + fsync + drop the cached handle) before it renames a file.
