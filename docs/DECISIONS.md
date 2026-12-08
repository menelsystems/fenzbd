# Deliberate divergences from sabnzbd

Format: **Area — what we do differently.** Why.

- **State persistence — SQLite for queue, job, article, history, RSS and stats; no pickled admin files.** Pickles are fragile across versions and can't be updated transactionally. A crash mid-write in sabnzbd can corrupt the queue.
- **Concurrency — a tokio actor (Engine) owns the queue state; other components send it typed commands.** sabnzbd uses threads, global singletons and `NzbQueueLocker`-style locks, which makes reasoning about races hard.
- **Config — one typed `Config` behind `ArcSwap`, loaded and saved through a lossless ini layer.** sabnzbd reads module-level option objects at call sites. We keep the same file format and keep unknown keys.
- **par2 — native verify and repair; no par2cmdline or multipar subprocess.** It avoids parsing tool output and gives better progress reporting, and it lets us use positional reads instead of extra file copies.
- **7z and zip — extracted natively.** Only RAR shells out to `unrar`, because RAR decompression has no mature pure-Rust implementation.
- **Article assembly — decoded parts are written straight to their final offsets with positional writes.** sabnzbd buffers articles in an article cache and assembles files in order. Writing at offsets removes most cache memory pressure.
- **yEnc decode (fenzbd-yenc) — damaged articles return `Ok` with data plus a typed `damage` list; only "no header" and "no data" are errors. CRC is computed in Rust (crc32fast) for every decode and exposed as `Verification::{Match,Mismatch,Missing}`; `pcrc32` is preferred and `crc32` is used only when the article carries the whole file.** sabnzbd raises `BadData`/`BadYenc` through exceptions and has sabctools hand back a nullable CRC; a plain result with flags lets the downloader decide between retrying another server and keeping the data for par2. File names that are not valid UTF-8 are read as Latin-1. UU continuation parts (no `begin` line) need the explicit `decode_uu` entry point because they cannot be auto-detected.
