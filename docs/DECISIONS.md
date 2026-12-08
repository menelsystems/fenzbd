# Deliberate divergences from sabnzbd

Format: **Area — what we do differently.** Why.

- **State persistence — SQLite for queue, job, article, history, RSS and stats; no pickled admin files.** Pickles are fragile across versions and can't be updated transactionally. A crash mid-write in sabnzbd can corrupt the queue.
- **Concurrency — a tokio actor (Engine) owns the queue state; other components send it typed commands.** sabnzbd uses threads, global singletons and `NzbQueueLocker`-style locks, which makes reasoning about races hard.
- **Config — one typed `Config` behind `ArcSwap`, loaded and saved through a lossless ini layer.** sabnzbd reads module-level option objects at call sites. We keep the same file format and keep unknown keys.
- **par2 — native verify and repair; no par2cmdline or multipar subprocess.** It avoids parsing tool output and gives better progress reporting, and it lets us use positional reads instead of extra file copies.
- **7z and zip — extracted natively.** Only RAR shells out to `unrar`, because RAR decompression has no mature pure-Rust implementation.
- **Article assembly — decoded parts are written straight to their final offsets with positional writes.** sabnzbd buffers articles in an article cache and assembles files in order. Writing at offsets removes most cache memory pressure.
- **Store (fenzbd-store) — stats are one row per (server, local day); day/week/month sums are derived at query time instead of kept as resettable counters.** sabnzbd's bpsmeter resets dicts at period boundaries and pickles them; derived sums cannot drift or lose a reset, and the daily timeline for `server_stats` is the raw data. Live bps smoothing stays in memory.
- **Store — queue articles are rows keyed `(file, number)` and finished files drop their article rows; `tried_servers` is a 64-bit bitset.** Keeps the table to outstanding work so restart loads only pending articles; a restart loses nothing and needs no `reset_lost_articles` pass (an article is `Done` only after it is written). More than 64 configured servers are not tracked per article.
- **Store — history search keeps sabnzbd's `LIKE` wildcards (`_` and `%` unescaped) and its `^`/`$` quirks; history `pp` is stored as an integer, not the R/U/D letter; sabnzbd's `history1.db` is not read.** Observable search results stay compatible while the schema is ours.
- **Store — one writer connection plus one WAL reader connection behind mutexes (sync API), not a pool.** SQLite has one writer anyway; the reader keeps API reads from queueing behind large engine batches.
