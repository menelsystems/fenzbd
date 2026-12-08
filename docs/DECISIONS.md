# Deliberate divergences from sabnzbd

Format: **Area — what we do differently.** Why.

- **State persistence — SQLite for queue, job, article, history, RSS and stats; no pickled admin files.** Pickles are fragile across versions and can't be updated transactionally. A crash mid-write in sabnzbd can corrupt the queue.
- **Concurrency — a tokio actor (Engine) owns the queue state; other components send it typed commands.** sabnzbd uses threads, global singletons and `NzbQueueLocker`-style locks, which makes reasoning about races hard.
- **Config — one typed `Config` behind `ArcSwap`, loaded and saved through a lossless ini layer.** sabnzbd reads module-level option objects at call sites. We keep the same file format and keep unknown keys.
- **par2 — native verify and repair; no par2cmdline or multipar subprocess.** It avoids parsing tool output and gives better progress reporting, and it lets us use positional reads instead of extra file copies.
- **7z and zip — extracted natively.** Only RAR shells out to `unrar`, because RAR decompression has no mature pure-Rust implementation.
- **Article assembly — decoded parts are written straight to their final offsets with positional writes.** sabnzbd buffers articles in an article cache and assembles files in order. Writing at offsets removes most cache memory pressure.
- **Archive extraction — every attempt extracts into a hidden staging directory inside the destination and is moved into place only on success.** sabnzbd extracts straight into the destination and leaves partial files after a wrong-password attempt. Staging makes password retries and cancellation clean and lets overwrite/flatten be applied uniformly for zip, 7z and RAR.
- **Archive passwords — always try without a password first, then each candidate in order; the report says which one worked.** Unencrypted archives are never reported as using a password, and an unrar that reports a wrong password as a CRC error is still retried.
- **Archive detection — missing volumes are computed from names and reported before any tool runs; obfuscated multi-volume RAR sets are not guessed.** Only single archives are recognised by magic bytes (zip only for extension-less names, so jar/docx/epub are left alone). Volumes of an obfuscated multi-volume set cannot be ordered or found by `unrar` without proper names, so they are returned as "others" for the caller to rename first.
- **Split zip (`.z01`...) — detected but extraction returns `Unsupported`.** The zip crate cannot read multi-segment archives, and these are rare on Usenet.
- **File join — written to a temp file and renamed into place, originals are never deleted by the join, sequence gaps fail before writing.** sabnzbd appends in place, deletes parts as it goes and only notices a gap afterwards.
- **unrar invocation — `-o+` is always used because extraction targets an empty staging directory; the overwrite policy is applied when committing.** sabnzbd passes `-o-`/`-or` to unrar. Also `--` is passed before the archive path and stdin is closed rather than answering prompts; disk-full/write errors kill the process immediately.
