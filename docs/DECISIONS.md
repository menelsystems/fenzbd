# Deliberate divergences from sabnzbd

Format: **Area — what we do differently.** Why.

- **State persistence — SQLite for queue, job, article, history, RSS and stats; no pickled admin files.** Pickles are fragile across versions and can't be updated transactionally. A crash mid-write in sabnzbd can corrupt the queue.
- **Concurrency — a tokio actor (Engine) owns the queue state; other components send it typed commands.** sabnzbd uses threads, global singletons and `NzbQueueLocker`-style locks, which makes reasoning about races hard.
- **Config — one typed `Config` behind `ArcSwap`, loaded and saved through a lossless ini layer.** sabnzbd reads module-level option objects at call sites. We keep the same file format and keep unknown keys.
- **par2 — native verify and repair; no par2cmdline or multipar subprocess.** It avoids parsing tool output and gives better progress reporting, and it lets us use positional reads instead of extra file copies.
- **7z and zip — extracted natively.** Only RAR shells out to `unrar`, because RAR decompression has no mature pure-Rust implementation.
- **Article assembly — decoded parts are written straight to their final offsets with positional writes.** sabnzbd buffers articles in an article cache and assembles files in order. Writing at offsets removes most cache memory pressure.
- **NNTP TLS — rustls (`ring` provider, webpki-roots) instead of OpenSSL; `ssl_ciphers` is accepted but ignored; no STARTTLS.** rustls only offers a fixed modern suite set and avoids a C dependency. `ssl_verify` maps to `Verify::{None, Medium (chain only, host name ignored), Strict}`.
- **NNTP connection health — a transport error marks the `Connection` broken and every later call fails fast (`is_broken()`); the owner discards it.** sabnzbd resets sockets in place; here a connection that may be out of sync with the response stream is never reused. Negative replies (430, 480, ...) keep it usable.
- **NNTP bodies — `BODY` returns raw, still dot-stuffed bytes with the terminator removed; `fenzbd-yenc` unstuffs inline.** Saves a full copy and pass over each article.
- **NNTP speed limit — core supplies a `RateLimiter` (returns a pause per read) rather than the client owning a token bucket.** Keeps the limit global across connections.
