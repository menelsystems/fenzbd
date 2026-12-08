# Deliberate divergences from SABnzbd

fenzbd is a drop-in replacement for SABnzbd. "Drop-in" means the external contract is exact:

- the `/api` (every mode, JSON/XML/text output, error shapes, auth),
- the `sabnzbd.ini` file format (read, write, unknown keys preserved),
- script environment variables, CLI flags that people put in service files, and the web UI's API usage.

Everything behind that contract is redesigned. This file lists every place where fenzbd behaves
differently from SABnzbd on purpose, one entry per decision, grouped by crate. Where the code and
an older note disagreed, the code won and this file reflects the code.

Entry format: **what we do differently** — why (and user-visible impact, if any).

## Cross-cutting

- **State lives in SQLite (queue, jobs, articles, history, RSS, stats); no pickled admin files.** — Pickles are fragile across versions and cannot be updated transactionally; a crash mid-write can corrupt SABnzbd's queue. Impact: the queue and history of an existing SABnzbd install are not migrated.
- **A tokio actor (the engine) owns all queue state; other components send it typed commands.** — SABnzbd uses threads, global singletons and `NzbQueueLocker`-style locks, which makes races hard to reason about.
- **One typed `Config` snapshot, loaded and saved through a lossless ini layer.** — SABnzbd reads module-level option objects at call sites. We keep the file format and keep unknown keys, comments and ordering.
- **par2 verify and repair are native Rust; no par2cmdline or multipar subprocess.** — Avoids parsing tool output, gives real progress reporting, and allows positional reads instead of extra file copies.
- **7z and zip are extracted natively; only RAR shells out to `unrar`.** — RAR decompression has no mature pure-Rust implementation. Impact: `unrar` must be installed for RAR.
- **Decoded article parts are written straight to their final offsets with positional writes.** — SABnzbd buffers articles in a cache and assembles files in order. Writing at offsets removes most cache memory pressure.
- **TLS is rustls (`ring` provider) everywhere; no OpenSSL.** — No C dependency and a fixed modern cipher set. Impact: `ssl_ciphers` is accepted but ignored.
- **File operations that can fail half-way (config save, repair output, archive extraction, file join, moves across devices) go through a temp file or staging directory and are renamed into place.** — A crash or cancel leaves the original untouched; SABnzbd writes in place and can leave partial files.

## fenzbd-yenc

- **Damaged articles return `Ok` with the data plus a typed `damage` list; only "no header" and "no data" are errors. CRC is computed in Rust (crc32fast) on every decode and exposed as `Verification::{Match,Mismatch,Missing}`; `pcrc32` is preferred and `crc32` is used only when the article carries the whole file.** — SABnzbd raises `BadData`/`BadYenc` and gets a nullable CRC from sabctools. A plain result with flags lets the downloader choose between retrying another server and keeping the data for par2.
- **File names that are not valid UTF-8 are read as Latin-1.** — Never fails on odd subjects/headers.
- **UU continuation parts (no `begin` line) need the explicit `decode_uu` entry point.** — They cannot be auto-detected.

## fenzbd-nntp

- **TLS uses rustls (`ring`, webpki-roots); `ssl_ciphers` is accepted but ignored; no STARTTLS.** — rustls offers only a fixed modern suite set. `ssl_verify` maps to `Verify::{None, Medium (chain only, host name ignored), Strict}`.
- **A transport error marks the `Connection` broken and every later call fails fast (`is_broken()`); the owner discards it.** — SABnzbd resets sockets in place. A connection that may be out of sync with the response stream is never reused. Negative replies (430, 480, ...) keep it usable.
- **`BODY` returns raw, still dot-stuffed bytes with the terminator removed; `fenzbd-yenc` unstuffs inline.** — Saves a full copy and pass over each article.
- **The speed limit is a `RateLimiter` supplied by the caller (returns a pause per read), not a token bucket inside the client.** — Keeps the limit global across connections.

## fenzbd-nzb

- **File names are derived from the subject on demand (`NzbFile::filename()`, never empty), not stored.** — Less state; par2 volume info (`Par2Volume::blocks` is `Option`, absent for `vol01-`/`vol-01`) comes from the file name, and the par2 crate refines it later.
- **A document with no valid file is `Error::NoFiles`; repaired input (duplicate/bad segments, empty files) is counted in `Nzb::report`, not only logged.** — Callers can show what was fixed.
- **Raw unescaped `<id>` inside `<segment>` is not accepted (not well-formed XML); only escaped or CDATA brackets are stripped. Unknown entities such as `&nbsp;` are kept verbatim; undeclared non-UTF-8 input is read as windows-1252.** — Strict XML parser with the tolerance real NZBs need.
- **`Nzb::md5sum` follows SABnzbd exactly (raw segment text, before dup/size checks); duplicate `<file>` entries are dropped per SABnzbd's `__eq__` and counted.** — Duplicate detection keys stay compatible.
- **`sanitize_foldername` and `sanitize_filename` map `.`, `..` and `__ADMIN__` to `unknown`; `sanitize_path` is the `allow_subdirs` variant.** — SABnzbd returns `.`/`..` unchanged. This crate's `FsRules` is the single implementation used by sorting too.
- **`JobName` is a struct (name, password, category), not a tuple.** — Self-documenting.
- **Input is capped at 256 MiB, plain or decompressed; broken zip members are skipped.** — Defuses zip/gzip bombs.

## fenzbd-par2

- **Repair writes each rebuilt file to a hidden temp file next to its target, checks it slice by slice and as a whole against the par2 MD5s, then renames it over the damaged file. No `.1` backups are left. A damaged target replaced by a misnamed good copy is first moved aside and restored if the rename fails. A failed or cancelled repair leaves the originals untouched.** — par2cmdline keeps `.1` backups (SABnzbd deletes them in cleanup anyway).
- **Extra files named `<target>.001`, `.002`, ... (contiguous, 3-4 digits) are scanned as one joined stream.** — A split file is rebuilt from its pieces without spending recovery blocks on slices that straddle piece boundaries. par2cmdline scans each piece alone.
- **Recovery slices are picked greedily in exponent order, skipping any linearly dependent on those already picked; if the blocks cannot span the missing slices, repair returns `Error::Unsolvable { needed, usable }`.** — A spare block is used when one exists; the caller can fetch `needed - usable` more blocks (sabctools' `RECOVERY_UNSOLVABLE`).
- **A missing or damaged file outside the recoverable set does not block repair of the rest; unrecoverable files are listed in `RepairOutcome::unrecoverable`.** — Partial repair instead of all-or-nothing.
- **Created sets put zero-length files in the non-recoverable part of the main packet; when verifying, a missing empty file counts as repairable and is recreated.** — Empty files have no slices to protect.
- **`RecoverySet::load` picks the set with the most valid packets, not the set of the first packet; packets whose ids do not check out (main packet MD5 not the set id, file description id not matching its contents) are rejected.** — Robust against mixed or corrupted input.
- **Slice size is capped at 2^32 bytes (as in par2cmdline); critical packets over 4 MiB are ignored.** — Bounds memory on hostile input.

## fenzbd-archive

- **Every extraction attempt writes into a hidden staging directory inside the destination and is moved into place only on success.** — SABnzbd extracts straight into the destination and leaves partial files after a wrong-password attempt. Staging makes retries and cancellation clean and applies overwrite/flatten uniformly for zip, 7z and RAR.
- **Commit is all-or-nothing and never deletes directories.** — A pre-flight pass checks for file/directory clashes and symlinked directories before anything moves; the overwrite policy only ever removes files.
- **Passwords: try without a password first, then each candidate in order; `password_used` says which worked. A CRC error is retried with the next password only when the archive is known or likely encrypted (7z coder flag, zip entry flag, unrar output mentioning encryption/password); plain damage fails fast. On an encrypted 7z, decode failures (not OS I/O errors) mean `WrongPassword`, also with no password.** — Unencrypted archives are never reported as using a password, and an unrar that reports a wrong password as a CRC error is still retried.
- **unrar is invoked with `-o+` always, `--` before paths, stdin closed and no `-y`; disk-full and write errors kill the process immediately.** — The stage is empty, so the overwrite policy is applied on commit instead of `-o-`/`-or`. A disk-full retry prompt must abort, not loop.
- **Missing volumes are computed from names and reported before any tool runs. Only single archives are recognised by magic bytes (zip only for extension-less names, so jar/docx/epub are left alone). Obfuscated multi-volume RAR sets are not guessed: the first volume goes to `orphan_rar_volumes`, the rest to `others` (as do duplicate volume numbers, with a warning), so the caller can rename (via par2) and detect again.** — Volumes of an obfuscated set cannot be ordered or found by `unrar` without proper names.
- **Split zip (`.z01`...) is detected and ordered, but `extract` returns `Unsupported`.** — The zip crate cannot read multi-segment archives, and they are rare on Usenet.
- **Absolute entry names are rebased under the destination (`/etc/passwd` becomes `dest/etc/passwd`); `..` components and drive prefixes are rejected.** — Path-traversal safety.
- **File join writes a temp file and renames it into place with the first part's permissions; originals are never deleted by the join; a sequence gap fails before anything is written.** — SABnzbd appends in place, deletes as it goes and only notices gaps afterwards.

## fenzbd-config

- **Saves write a temp file, fsync, then rename (plus a single-generation `.bak` before each save); new files are mode 0600. Writes through a symlinked ini replace the link target.** — SABnzbd truncates and rewrites in place, so a crash mid-write corrupts the file.
- **Only changed lines are touched and untouched defaults are not materialised.** — SABnzbd rewrites every registered option on each save. We keep the original text (comments, order, odd spacing, `!!!encoded!!!` passwords, unknown keys/sections) and emit a missing key only when its value is not the default (a brand-new file gets everything). Files SABnzbd wrote still round-trip byte for byte because they contain every key.
- **Every written value is re-parsed and refused if it would not read back identically; keys and section names containing `=`, `#`, `[` or `]` are quoted.** — Refuse instead of silently corrupting.
- **Parsing is a lenient superset of configobj: empty list items (`a,,b`) and malformed quoting (`'abc`) are read as text; duplicate keys are kept (both lines round-trip) and the last one wins with a warning. Duplicate sections and over-nested sections are still errors.** — Real-world files; the original text is preserved either way.
- **Line endings are kept per line, so mixed LF/CRLF files round-trip; new lines use the file's first line ending.** — Byte-identical round-trips.
- **New keys copy the indentation of their section's last key; new files use no indentation.** — Matches SABnzbd-written files; configobj's depth-based indent applies only when the file already used it.
- **Every option's default is normalised through its own clamp on load.** — SABnzbd leaves unset defaults unclamped (`history_retention_number` default 0 with min 1 reads back as 1 after one save). The in-memory state is canonical, so a fresh file reloads equal.
- **Only pure validators are enforced here (lowercase, extension and cleanup lists, `url_base`, octal `permissions`, default-if-empty, single indexer tags, RSS URL list).** — Validators that need the running system (script dir contents, DNS for `host`, colour scheme files, program-dir/queue checks) are left to the consumers.
- **Migrations are best-effort: the empty `cache_limit` migration is skipped (the engine derives a default from system memory); the hostname whitelist entry comes from `HOSTNAME`/`COMPUTERNAME`/`/etc/hostname` and is omitted when unknown.** — No article cache here.
- **`filterN` API params use ini list syntax (quotes stripped).** — SABnzbd's list splitter keeps the quotes of `"..."` items when a filter arrives through the API.
- **`ConfigStore::update` returns `Error::Locked` while `misc.config_lock` is set (`update_unlocked` exists for internal changes).** — SABnzbd silently skips the save but keeps the in-memory change.
- **`ConfigStore::update` takes a closure returning `Result`; an `Err` aborts without writing or publishing.** — `set_config_default` and `del_config` are all-or-nothing.
- **The current config is shared as `RwLock<Arc<Config>>`, not `ArcSwap`.** — Same snapshot semantics for readers with no extra dependency; can move to `arc-swap` without an API change. (PLAN.md originally named `ArcSwap`.)
- **`fenzbd_config::Secret` is a re-export of `fenzbd_core::Secret`; it wraps passwords, API keys and notifier tokens and redacts `Debug`.** — Config depends on core for the type (core does not depend on config), so there is one definition. `api_key`, `nzb_key` and notifier keys stay unmasked in the API like SABnzbd; passwords are masked as ten asterisks.

## fenzbd-sorting

- **Release names are parsed by a small regex rule pipeline instead of `guessit`.** — It reproduces only what sorting uses (title, year, season/episode lists including `E01-E03` ranges, dates, resolution, codecs, group, country (also `(US)`), episode title, proper/edition tags, CD/part). It is deliberately less clever (no language/subtitle model, a fixed uppercase country list) but deterministic and light; SABnzbd's own test cases and a ~100 name corpus pin the behaviour.
- **Planning is separate from applying: `plan_sort` is pure (paths and sizes in, `SortPlan` out) and folds SABnzbd's "rename inside the job folder, then move one level up" into one list of moves; `apply` performs them with unique-name collision handling and cleans up empty folders.** — Testable without a filesystem. Destinations must resolve inside an absolute `target_dir` (symlinks resolved); sanitising is the primary defence, this check the second.
- **Directory elements from a sort string are sanitised individually when the layout is built; file names when the plan is made. Both use the `fenzbd-nzb` implementation (`FsRules`, re-exported), as does `scan_password`.** — One canonical sanitiser.
- **Moves fall back to copy+delete only on cross-device errors; a failed copy removes the partial destination and a failed source removal rolls the copy back. With `overwrite` the rename replaces the destination atomically.** — No exists-then-remove race. (postproc has its own mover because it also moves directories.)
- **Sample detection is name-based; an optional `confirm_sample` hook replaces SABnzbd's hachoir duration check.** — Avoids a media-parsing dependency in a pure crate; the caller can inject a duration check.
- **`%ext` is substituted at file level wherever it appears, and a closing lowercase brace after `.%ext` no longer doubles the extension; `%ext` is never matched by `%e`.** — SABnzbd never substituted mid-string `%ext`.
- **Companion files in `VIDEO_TS`/`AUDIO_TS`/`BDMV` are never flattened or renamed by companion renaming; season-pack companion names use the lower-cased name.** — SABnzbd pulls them out of the disc structure when a bigger file is renamed next to them, and leaks `{}` markers.
- **Sequential (`CD1`/`Part 2`) detection runs on file base names, and companion renaming after a sequential rename skips every renamed part.** — SABnzbd matched on full paths by accident.
- **Deobfuscation extension correction uses a small built-in signature table (~20 common types) instead of `puremagic`; text is still classified `.nzb`/`.txt`; unknown binary content is left alone. Planning is split into pure `plan_*` functions plus `apply_renames`, so par2 name recovery can run first.** — No extra dependency.

## fenzbd-store

- **Stats are one row per (server, local day); day/week/month sums are derived at query time instead of kept as resettable counters.** — SABnzbd's bpsmeter resets dicts at period boundaries and pickles them. Derived sums cannot drift or lose a reset, and the daily timeline for `server_stats` is the raw data. Live bps smoothing stays in memory.
- **Queue articles are rows keyed `(file, number)`; finished files drop their article rows. `tried_servers` is a 128-bit set (two INTEGER columns, `fenzbd_core::ServerSet`; indexes >= 128 are dropped with a warning).** — The table holds only outstanding work, so a restart loads only pending articles and needs no `reset_lost_articles` pass (an article is `Done` only after it is written). Failed articles are loaded too so missing counts are exact.
- **History search keeps SABnzbd's `LIKE` wildcards (`_` and `%` unescaped) and its `^`/`$` quirks; history `pp` is stored as an integer, not the R/U/D letter; SABnzbd's `history1.db` is not read.** — Search results stay compatible while the schema is ours.
- **One writer connection plus one WAL reader connection behind mutexes (sync API), not a pool.** — SQLite has one writer anyway; the reader keeps API reads from queueing behind large engine batches.
- **`synchronous=FULL` in WAL mode.** — Article progress is flushed in batches, so the extra fsync per commit is cheap, and a power cut cannot lose a committed batch (NORMAL may).

## fenzbd-core

- **Core is shared vocabulary only: ids, `Priority`/`PostProcessing`/`JobStatus`, server types, the work/outcome types exchanged between engine and downloader, `PostJob`/`PostOutcome`, `Event`, `Clock`, `Secret`. No IO, no engine.** — The engine, downloader and post-processor are separate crates, so each can be tested against fakes. (PLAN.md's first crate table put the engine in core; it is in `fenzbd-engine`.)
- **`ServerSet` is a 128-bit inline mask with a sorted-vector spill for higher indices.** — Per-article "tried servers" with no allocation in practice; the store persists only the 128-bit part.
- **`Secret` redacts `Debug` and `Display`.** — Passwords and keys cannot leak through logs.

## fenzbd-downloader

- **A connect/login failure reports the batch already taken from `next_batch` as `Cancelled`, not `ConnectionFailed`.** — No request was sent, so the articles are not at fault and must not burn the engine's retry budget. `ConnectionFailed` is for failures after requests were written.
- **Connections open lazily, only when `next_batch` returns work; idle connections close after `idle_disconnect` (default 60 s).** — SABnzbd connects whenever the queue is non-empty; the `WorkSource` contract has no "peek".
- **"Too many connections" pauses only new connection attempts for that server for 10 minutes; established connections keep working and no `ServerEvent` is sent. Optional servers are deactivated.** — Matches SABnzbd's `block or (penalty and optional)`.
- **Required server login failure sends `RequiredServerDown{resume_after: 5 min}` and new connections wait 5 minutes; the server is never reported inactive.** — Required servers must not be silently skipped.
- **`ServerEvent::Active` is sent only after an `Inactive`/`RequiredServerDown`/connection-limit episode (on the next successful login); the engine assumes servers are active at start.** — No event noise.
- **`bad_cons` is counted per transport failure and reset on every article the server answers; optional servers with `bad_cons / connections > 0.3` are deactivated for 10 minutes.** — Same rule as SABnzbd, evaluated per failure instead of in the main loop.
- **There is no 10-minute TIMEOUT penalty: timeouts, resets and DNS/connect errors are transient, handled by reconnect with exponential backoff (`reconnect_delay`, default 5 s, doubling to 60 s) plus the `bad_cons` rule.** — SABnzbd waits the full server timeout after an error and 5 s otherwise.
- **UU-encoded articles are reported `Undecodable`.** — UU parts carry no offsets so they cannot be written positionally; SABnzbd appends them in order. Binaries on Usenet are yEnc.
- **Parts whose `=ypart` range ends beyond `=ybegin size` are `Undecodable`.** — SABnzbd discards them too; they must not extend the file.
- **Article offsets are never trusted: a part is written only if `=ybegin size` is present, at most 1 TiB, and `offset + len` (checked) is within `min(yEnc size, FileTarget::expected_size)`.** — Hostile-input safety; `expected_size` is a new optional field on core's `FileTarget`.
- **`crc_ok` is true when the CRC matched, or the article had no CRC and showed no damage. `Written{crc_ok:false}` means mismatch or visible damage, and the data is written anyway.** — par2 can repair it.
- **`Written` is reported after the positional write returned (page cache); durability is the engine's call via `close_file` (flush, fsync, drop the cached handle) before it renames a file.** — Avoids an fsync per article.
- **Writes after `close_file` fail with `WriteFailed`. A part file (and its directories) is created only on the first write to a path; after an LRU eviction it reopens without `create`, and the last 8192 closed paths are remembered.** — A late write cannot resurrect a file or a deleted job directory.
- **`ArticleOutcome::wire_bytes` is the received body size (zero for `NotFound`/`Exists`/failures); exact per-server totals come from `server_stats()`, counted at every socket read.** — With pipelined reads, per-article socket accounting is meaningless.
- **One token bucket shared by all connections of all servers is applied after each socket read (via `fenzbd_nntp::RateLimiter`, 50 ms burst credit).** — Replaces SABnzbd's 10 ms polling loop against `BPSMeter`.
- **Backpressure is a byte-budget semaphore (`write_budget_bytes`) on decoded bytes queued for writing; a connection waits when the disk is behind.** — Replaces the assembler-delay formula.
- **`reconfigure` keeps connections for servers whose spec is identical in every field; any other server is stopped and its replacement starts only after the old tasks exited. `shutdown` awaits stopped servers.** — A stale `Cancelled` cannot hit a freshly dispatched article.
- **Every batch has a drop guard that reports `ConnectionFailed` for requests that never got an outcome.** — Panic backstop.
- **`bind_ip` is ignored with a warning.** — The NNTP client has no bind option yet. Impact: a configured outgoing bind address is not honoured.

## fenzbd-engine

- **Dispatch uses one eligibility rule: an article goes to server `s` iff it is pending, `s` has not tried it, and every active server with a better priority has. Servers whose retention excludes the job count as having tried it. Per-job and per-file "nothing left for this server" sets (cleared when an article returns to the pool, fails on a server, or the server table changes) keep requests cheap on 100k+ article jobs.** — SABnzbd gets the same result through shared mutable try-lists that several threads reset.
- **Every eligible first article is handed out before any other article, and batches are filled across files and jobs up to the requested size.** — SABnzbd's first-article loop stops at the first in-flight article, and it stops after the first file or job that produced work. Download order is the same.
- **An article is missing only once every configured server, active or penalised, has tried it (or is excluded by retention). Servers with a better active server are served only from the per-file list of articles some server already tried.** — A penalised server always comes back, so a failure while the others are penalised waits instead of failing the article. SABnzbd counts only active servers. Keeps backup-server polls cheap on very large jobs.
- **par2 volumes are postponed at ingest, not when the par2 index is parsed: `name.volNN+MM.par2` is postponed when the NZB also has the matching `name.par2` index and the job's pp includes repair (and not `enable_all_par && !enable_par_cleanup`). If the index fails to download or parse, the smallest volume of the set is promoted. Obfuscated par2 names are not postponed.** — Same as SABnzbd's `promote_par2`.
- **Postponed volumes still fetch their first article, so names and 16 KiB hashes are learned; they appear in `PostJob.files` as `is_par2` with size 0, so post-processing can request them with `RetryRequest::FetchMoreBlocks`. A job can be sent back for more blocks at most 3 times.** — Bounded par2-on-demand.
- **Final file names are decided when a file completes (par2 16 KiB match > non-obfuscated yEnc name > subject name, de-collided with `.N`); until then the file is `__ADMIN__/<index>.part`. Files that complete before the par2 index arrives keep their yEnc/subject name; post-processing's par2 verify handles any rename.** — SABnzbd fixes the path after the first article.
- **A completed file's final name is persisted before the rename. A restart that finds the name on disk and no `.part` adopts the file; a missing `.part` although articles were written is an error, never an empty file. Close/rename failures are retried twice, 1 s apart; then the file is left out of post-processing, a warning is raised and the job fails with "Could not finish file ...".** — Crash safety.
- **Removing a job or files closes their part files in the downloader first, and finalisation never recreates a deleted job folder.** — Late writes are refused.
- **Pre-check `send_back` resets the job in place instead of re-parsing the stored NZB. Pre-check progress is never stored, so a restart during the check starts it again. File names, renames and CRCs are cleared when the real download starts.** — Simpler and cheaper.
- **Setting priority Paused (-2) through the API pauses the job and gives it a stateless priority, like adding with Paused priority.** — SABnzbd stores -2 as the priority without pausing.
- **Stop priority and hopeless aborts finalise the files that have data and drop the rest; the job goes to post-processing with `download_failure` set when it was aborted.** — Partial data is kept for the user.
- **Duplicate alternatives: on failure the next paused alternative with the same name, md5 or smart key is resumed; on success the alternatives are relabelled as duplicates. SABnzbd's discard and fail actions on success are not applied.** — Never destroys a queued job on success.
- **Retry of a history job re-uses its work dir and nzo id; files already in the directory are matched by exact NZB file name only.** — SABnzbd also matches substrings and recorded renames.
- **The unwanted-extension "move last rar after first rar" ordering quirk is not reproduced.** — Accidental behaviour.
- **Category wildcards (`newzbin` patterns) support `*` and `?` only; everything else is literal.** — SABnzbd builds a regex in which `.` matches any character.
- **Download time is wall time with articles in flight.** — SABnzbd derives it from per-article average speeds.
- **The quota is counted in wire bytes; per-server quota and expiry warnings are not implemented.** — Impact: no per-server quota warnings.
- **Encrypted RAR detection and direct unpack are not done during download; post-processing detects encryption. `pause_on_pwrar` is passed through in the config, and `direct_unpack` slots are always `null`.** — Impact: no direct unpack.
- **A disk-full write error also stops forced jobs until the next resume.** — Forced jobs cannot fill a full disk forever.
- **The snapshot is rebuilt and published only from the 250 ms tick (at most 4 Hz).** — Bounds API snapshot cost.

## fenzbd-postproc

- **One inherent `PostProcessor::process(job, progress, cancel)`; no trait here. Heavy work runs in one `spawn_blocking` call, and a small task turns the `CancellationToken` into an `AtomicBool` that par2, archive, file join and the script runner poll. Cancellation yields `Failed` with "Post-processing was aborted" and `PpStatus::DownloadFailed`.** — The engine can wrap it.
- **`PostConfig` is a plain struct mapped from `fenzbd_config::Config` (`PostConfig::from_config(&cfg, &roots)`); `PostConfig::new(complete_dir)` gives SABnzbd defaults for tests. Options not in SABnzbd's config (`unpack_check`, `fail_on_crc`, `empty_postproc`, `par_option`, `quick_check`) do not exist; RAR-based verification (`unrar t` without par2/SFV) and the RAR renamer are not implemented.** — Archive detection already resolves obfuscated names by magic bytes, and a failed extraction reports the same error.
- **Postponed par2 volumes are signalled through `PostJob::files`: an `is_par2` `FileInfo` whose file is missing or empty is a postponed volume, with its block count from its name. When verification is short of `N` blocks and postponed volumes hold at least `N`, the outcome is `RetryRequest::FetchMoreBlocks { set, blocks: N }` with status `Fetching` and nothing moved; otherwise "Repair failed, not enough repair blocks (N short)". An `Unsolvable` error asks for `needed - usable` more.** — Drives par2-on-demand.
- **Quick check compares `FileInfo.crc32` and size with the par2 file CRC32; misnamed files with an equal CRC are renamed to the par2 name (even if the check fails overall, like SABnzbd). A failing quick check falls through to a full verify of that set only. `__verified__` bookkeeping is not kept; a retried job re-verifies.** — Cheap compared with the download.
- **par2 sets are grouped by set id, not file name; par2 files of a verified set are deleted when `enable_par_cleanup` (independent of pp level, like SABnzbd). `.1` copies, donor files and joinables used by repair are left to later steps.** — Differently named volumes of one set stay together; two sets with one base name stay apart.
- **SFV checks only `*.sfv` files.** — No content sniffing.
- **Unpack password order is `PostJob::passwords`, then the password file; the archive crate always tries "no password" first. `Trying unrar with password ...` stage lines are not emitted; `SAB_CORRECT_PASSWORD` is the one that worked.** — SABnzbd puts `""` last when the user gave a password.
- **Unpack failure is sticky: once a set fails the job's error stays set. Failures of nested (depth > 1) and `.1`/`.2` duplicate sets are ignored. `Unpack` failure lines are written only for RAR (like SABnzbd). Tar extraction is not implemented.** — SABnzbd lets a later step overwrite the error.
- **Direct-unpacked sets are skipped; the engine must leave whatever it extracted in `work_dir`.** — The leftover move picks it up.
- **NZB-only downloads are moved to `<work_dir>/__ADMIN__/new_nzbs/` and returned in `PostOutcome::new_nzbs`; the engine must enqueue them before it purges the work dir. A hand-over failure fails the job ("Failed to hand over NZB file to the queue"), leaves the NZB in the unpack folder, and `new_nzbs` lists only files that were moved.** — The complete folder is not touched.
- **`download_failure` and empty jobs run the user script (`SAB_PP_STATUS=-1`) and leave files in the job folder. `_FAILED_<name>` is used only when unpacking started and then failed. Precheck jobs fail with "Download might fail, only 0.0% of required X% available".** — Same as SABnzbd, except the job carries no availability figure.
- **Sorting uses the category's folder only when no sorter matches; a sorter's folder must stay below the complete dir unless the sort string is absolute (otherwise the sorter is ignored with a warning).** — Containment check.
- **Category folders may be absolute (send a category to another disk); a folder containing `..` is ignored and falls back to the default category's.** — Path safety.
- **Shared (`one_folder`) category folders: sample removal, permissions, cleanup and `storage` touch only the job's own tracked files (`storage` is the single file, or the folder for several). Directories are never chmod'ed.** — Other jobs' files in a shared folder are safe.
- **Samples need a name match (`fenzbd_sorting::is_sample_name`) plus either an archive/NZB extension or a video file of at most 100 MiB.** — Stand-in for SABnzbd's two-minute duration check; there is no hachoir equivalent. `Proof.of.Life.mkv` at full size survives.
- **Moves rename first and copy only on `CrossesDevices`: copy to a hidden temp name beside the target, fsync, rename, delete the source (directories recursively the same way). Failures remove only the temp copy.** — Never leaves a half-copied target.
- **Stale `_UNPACK_<name>[.N]` folders are deleted when a new attempt starts.** — A retry reuses the plain name; assumes one job name is never unpacked twice concurrently.
- **Scripts must resolve (symlinks included) inside the script folder, run in their own process group (killed on cancel), are wrapped with `nice`/`ionice` when configured and installed, and captured output (stdout+stderr merged via `std::io::pipe`) is capped at 1 MiB. Cancellation does not wait for grandchildren holding the pipe.** — Containment and no hangs. `SAB_AGE`, `SAB_FAILURE_URL`, `SAB_GROUP` and `SAB_7ZIP_COMMAND` are empty (not part of `PostJob`); `SAB_STATUS` is `Running` as in SABnzbd.
- **`PostJob::unwanted_ext_override` skips unwanted-extension removal.** — Lets the engine override per job.

## fenzbd-services

- **Services depend on the small `QueueControl` trait, never on the engine; `fulfil_url_job`/`add_nzb` return a typed `ControlError` (`Retry`, `Rejected`, `NoFiles`, `Failed`) mirroring SABnzbd's `AddNzbFileResult`.** — Scheduler, URL grabber, dir scanner and RSS are tested with a recording fake, and each keeps SABnzbd's reaction to each result.
- **Configuration is read live through `ConfigSource` on every tick; the scheduler also accepts `reload()`.** — Matches SABnzbd's change callbacks (rss_rate, schedlines, dirscan_dir) without a restart protocol.
- **Store work runs in `spawn_blocking`.** — The store does synchronous fsync-per-commit writes and scans can touch hundreds of rows.
- **RSS: own quick-xml RSS/Atom reader instead of feedparser.** — Covers titles, enclosures, atom links, `newznab`/`nZEDb`/`nntmux` `attr` elements (any prefix), `cattext`, size fallbacks (newznab `size` before the description scrape) and date formats. Items without a title are dropped, where feedparser would mark the whole feed "Incompatible".
- **RSS filters use `fancy-regex` (look-around and back-references work); patterns are lower-cased first as in SABnzbd, so `re:\D` means `\d`. An uncompilable pattern logs a warning and never matches.** — Python-like regex semantics.
- **`F`/`S` rules derive season/episode from the title with a small `SxxEyy`/`1x02` matcher.** — Keeps this crate independent of `fenzbd-sorting`.
- **Kept on purpose, although odd: an already-known good item fetched again counts as starred (never auto-downloaded); with no rule category and no indexer category, the category's pp/script replace the feed's own defaults; once any rule decided, the category priority is not applied.** — SABnzbd's `evaluate` behaviour.
- **A `rss_scan` schedule line suppresses the interval scan only while it is enabled.** — SABnzbd suppresses it even for disabled lines.
- **`ProcessOptions::{SCHEDULED, PREVIEW, FORCE_DOWNLOAD, REEVALUATE}` name the four ways SABnzbd calls `process_feed`; the first scan of a feed is not tied to `ignore_first` alone.** — Explicit instead of flag soup.
- **A match is stored as `Bad` until the URL grabber accepted the URL, then flagged `Downloaded`.** — A failed hand-over is retried by the next scan.
- **Schedules fire in local naive time with no DST handling.** — "07:30" always means 07:30 on the wall clock, and a clock jump makes missed occurrences run in order.
- **Missed events are not replayed after a long gap: stalls shorter than 2x the poll interval (30 s) run due events in order; a longer gap, or a clock set backwards, skips ahead and applies only the state `analyse()` yields (pause, post-processing, speed limit, quota, servers). Shutdown, restart and backup are never run late.** — Avoids replaying stale actions.
- **Built-in tasks (midnight history purge, bandwidth-meter rollover and server expiry check, 10-minute server quota check) are emitted as `Housekeeping` calls; the quota-reset time and the daily version check are owned by the engine/daemon.** — Single owner per piece of state.
- **Timed pause lives in the scheduler (`Scheduler::pause_for`, `pause_int`), not in `QueueControl`; `resume` while a timed pause runs does nothing (it resumes itself).** — The scheduler owns the generation counter beside the timer; the trait only has `pause()`/`resume()`.
- **Startup analysis ignores `days` fields that are neither digits nor `*`, while the running scheduler treats them as every day (both as in SABnzbd). Hours/minutes out of range make a line bad.** — SABnzbd accepts such lines and never fires them.
- **The URL grabber hands the body to the engine in memory (`FetchedNzb`) instead of via a `future/` temp file.** — The engine removes nothing.
- **URL grabber bodies are capped at 64 MiB compressed and decompressed (overflow fails the job; gzip is decoded while streaming); an HTML page (login/error page) with no usable extension fails at once with "Unusable NZB file".** — Instead of retrying ten times. RSS feeds are capped at 10 MiB (gzip supported).
- **`X-DNZB-Password` sets the job password when none was given.** — SABnzbd stores it in `nzo_info`.
- **`401`/`404` are decided from the HTTP status; `Retry-After` on any other failing status is honoured; DNS/certificate errors are recognised from the reqwest/rustls error text.** — urllib raised exceptions.
- **Directory scanner state (ignored/suspected files) is in memory only.** — After a restart a bad file is attempted once more (SABnzbd persists `watched_data2.sab`).
- **The scanner reads the file, sends the bytes to `add_nzb`, then deletes it. Rejected or unparsable files stay in the folder. If a deletion fails the file is ignored, so a job is never added twice. `Retry`/`Unavailable` are retried at the next scan; only `Failed` waits for the file to change.** — SABnzbd deletes inside the engine.
- **Dir scanner limits: skips files over 128 MiB, at most 8 imports at once, never follows symlinks (files or category folders). The category comes from the first-level folder (case-insensitive); the `{{category}}` file-name prefix is left for the engine.** — Safety and bounded load.
- **Apprise: no Python Apprise library. `apprise_urls` entries are `apprise(s)://host[:port]/[path/]token` (Apprise API server, POST `/notify/<token>`), `json(s)://` (Apprise's JSON webhook format) or plain `http(s)://` (an Apprise API URL). Other schemes (`pbul://`, `discord://`, `xml://`, ...) are reported as unsupported.** — Per-type enable flags and target overrides behave as in SABnzbd. Impact: only those URL schemes work.
- **A generic webhook is available through `json(s)://` URLs in `apprise_urls`.** — The config schema has no webhook section and no ini keys were added.
- **Email is SMTP via lettre: implicit TLS on port 465, STARTTLS elsewhere. Certificates are verified (webpki roots). With account and password set, TLS is mandatory ("Failed to initiate TLS connection" rather than sending the password in clear); without credentials STARTTLS is used when offered, plain otherwise.** — SABnzbd tries SMTP_SSL on every port first and its smtplib does not verify certificates.
- **Email header injection is blocked: variable values have line breaks masked while the template renders (spaces in headers, line breaks kept in the body); `Name <addr>` headers encode only the display name.** — Security.
- **Email templates use a small renderer for the Cheetah subset the shipped templates need (`$var`, `##` comments, `if/else/end if`, inline `if .. then .. else`, `for`, `slurp`). Only English templates are embedded; `email_dir` custom templates (`<prefix>-*.tmpl`) work as in SABnzbd. Non-ASCII subjects use RFC 2047 base64, bodies base64.** — No Cheetah dependency.
- **Job-detail mails (`endjob`, `rss`, `badfetch`) have dedicated methods; `endjob_mail` applies `email_endjob` (0/1/2) and `email_cats` itself.** — `Event` carries no stage log or script output.
- **Pushbullet reports non-200 responses as errors.** — SABnzbd only logs them; this makes the test button meaningful.
- **Desktop notifiers (ncenter, acenter, ntfosd) are accepted and logged; nothing is shown.** — No desktop integration.
- **Warning/error notifications are de-duplicated by text for 60 s.** — SABnzbd keys on the log call site, which does not exist here.
- **`nscript` runs with `SAB_NOTIFICATION_TYPE/TITLE/MESSAGE/PARAMETERS`, `SAB_API_KEY`, `SAB_API_URL` and `SAB_VERSION`, refuses script names containing path separators, and its output is capped at 64 KiB; the script must resolve inside `script_dir`.** — Containment.
- **TLS provider is `ring` only: reqwest is built with `rustls-no-provider`, lettre uses `ring`, and `fenzbd_services::install_crypto_provider()` installs ring as the rustls default (services call it before building HTTP clients; the daemon calls it at startup).** — One provider, no OpenSSL.

## fenzbd-api

- **`Backend` is an `async-trait` object (`Arc<dyn Backend>`) with semantic data types; all SABnzbd string formatting happens in the API crate. Rarely used extras (notifier tests, orphans, nzbsearch, certs, backup, log) have "not supported" defaults.** — The boxed future per call is negligible next to an HTTP request, and the dyn seam keeps the router non-generic and lets `FakeBackend` (feature `testing`) drive contract tests and UI work.
- **`Backend::config()` returns `Arc<ConfigStore>` so config writes run on the blocking pool; history archive/delete/purge/mark-completed go through `Backend` (defaults use the store).** — The engine can coordinate with post-processing.
- **History is read and written straight from `fenzbd-store` (via `spawn_blocking`); the backend supplies only post-processing items, the history revision and file deletion. History size totals come from the stats, as SABnzbd's BPSMeter sums.** — History comes from the store.
- **Sessions are in memory only (no `sessions.sab`); logins do not survive a restart. Only token hashes are kept; the 14-day idle / 90-day absolute expiry and credential-fingerprint invalidation are kept.** — Persisting them would be a small store addition. Impact: users log in again after a restart.
- **CSRF: `index.html` gets `<meta name="fenzbd-csrf">` (HMAC of the session cookie, or the anonymous identity when login is bypassed); `X-SABnzbd-CSRF` plus the cookie authenticates `/api`, and `/logout` requires it.** — The embedded UI also gets the api key injected into `index.html` and calls `/api` with `apikey`.
- **Login failure returns HTTP 401 with the login form and message; the throttle is 5 failures per client IP in 300 s, then 429 with `Retry-After`.** — SABnzbd re-renders the page.
- **An `inet_exposure` check with an unresolvable proxy chain is allowed when the call's level is within the exposure and denied (with the reason) otherwise.** — Fail closed for sensitive calls.
- **XFF trust: peers that are loopback or "local" are trusted when `verify_xff_header` is on (there is no `xff_trusted_hosts` option); the client is the right-most untrusted address. `X-Forwarded-Proto` is honoured only from such a trusted proxy.** — No new ini key.
- **Missing `ConnectInfo` fails closed (peer treated as `0.0.0.0`, external); `serve()` always supplies it.** — Safe default.
- **Authentication happens before large bodies are buffered: `mode`/`apikey` (or cookie + CSRF token) are read from the query string first; only an authenticated `addfile`/`retry` may exceed the 1 MiB pre-auth cap (up to 256 MiB). File fields above 8 MiB are spooled to a temp file (`AddSource::Spooled`); at most 64 fields, 64 KiB per text field. Malformed, truncated or over-limit bodies return 400/413.** — Clients that put the key only in the body are limited to 1 MiB.
- **`queue&name=pause|resume` always returns `nzo_ids` as a list.** — SABnzbd emits `false` when no ids were given.
- **`history` with `limit=0` and `history_limit=0` means unlimited.** — SABnzbd's arithmetic returns no rows in that corner.
- **Gzip of large response bodies is not implemented; `mode=showlog` returns what `Backend::log_file` provides (the backend scrubs secrets).** — Not worth it for a LAN API.
- **`browse` adds a `..` parent entry, skips hidden entries unless `show_hidden_folders`, and has no Windows drive list.** — Unix focus.
- **`mode=test_server` does hostname/connection/masked-password validation in the API crate; a masked password is replaced by the stored password of the named server.** — Matches the UI's flow.
- **The embedded UI is `rust-embed` over `ui/` (read from disk in debug builds); `build.rs` creates the folder when absent; `mock.js` is excluded. CSP is `default-src 'self'; img-src 'self' data:`.** — A single binary with a strict CSP.

## fenzbd (binary)

- **`-d/--daemon` forks before the async runtime exists (Unix, `daemonize` crate): double fork, `setsid`, umask 077, stdout/stderr to `logs/sabnzbd.error.log`. The launching process exits only after the daemon has bound its port and written `--pidfile`/`--pid`, so systemd `Type=forking` with `PIDFile=` sees a ready service. The working directory is the ini folder, not the program folder. On Windows `-d` is ignored with a warning.** — Unlike SABnzbd the parent waits for readiness. `Type=simple` without `-d` is the recommended setup.
- **`--repair` / `--repair-all` (and the `repair-all.sab` marker from `mode=restart_repair`) re-add orphaned job folders from their stored NZB and start paused.** — The queue is in SQLite and loaded transactionally, so there is no pickle queue to rebuild.
- **The database is `admin/fenzbd.db`; it replaces `history1.db`, `queue10.sab`, `totals10.sab` and the other admin pickles, and SABnzbd's files are not read.** — See the cross-cutting entry on state.
- **Size-based log rotation is done in-house: `sabnzbd.log` rotates by `max_log_size` / `log_backups` in SABnzbd's line format (`2024-01-31 12:00:00,123::INFO::[module:line] message`).** — `tracing-appender` rotates only by time.
- **Ignored flags: `-b/--browser`, `-n` (never opens a browser), `-t/--templates` and `-2` (one built-in UI; a warning is logged), `-w` (requests are logged at debug level), `--new` (never hands NZBs to a running instance; positional NZBs are added to this instance after start).** — Keeps existing unit files working.
- **Restart re-executes the binary (`exec` on Unix) with SABnzbd's preserved arguments (`-d -f --console --https --pid --pidfile -s`, plus `-p` when paused and `--autorestarted`).** — Same restart contract.
- **HTTPS speaks HTTP/1.1 only, and a broken certificate stops startup: the API's host-header check needs a `Host` header, and HTTP/2 sends `:authority`. A self-signed certificate for `localhost`/`127.0.0.1` is generated into the admin dir (`server.cert`/`server.key`) when missing, as SABnzbd does. With `enable_https` and no `https_port` the main port serves HTTPS only. If the certificate or key cannot be loaded or do not match, startup fails instead of falling back to plain HTTP. Generated pairs are written to temp files and renamed together.** — No silent downgrade to HTTP.
- **Configuration changes are applied by polling `ConfigStore` every 250 ms (pointer comparison of the published `Arc<Config>`) and pushed to the engine (`set_config`, `set_servers`, which also reaches the downloader), the post-processor and the scheduler.** — `ConfigStore` has no change notifications. Settings that need a restart in SABnzbd (host, port, HTTPS, log dir) still need one.
- **Port selection: when the configured port is in use and `fixed_ports` is off, the next ports in steps of 5 are tried (10 attempts) and the chosen port is saved, like `find_free_port`. Port `0` binds an ephemeral port (the test harness uses this). There is no probe for an already running instance.** — Simpler.
- **The smart-duplicate key (`title/season/episode`, `title/y/m/d`, `title`) is computed in the binary from `fenzbd-sorting::guess_release`, mirroring `NzbObject.set_duplicate_key`.** — Keeps the engine independent of sorting.
- **`status`/`fullstatus` fields that are always empty or zero: per-connection details (`servers[].connections`, `ip_address`, `canon_name`, `ssl_info`), `orphan_folders`, `delayed_assembler`, `loadavg`, `pystone`, disk-speed and bandwidth benchmarks (`downloaddirspeed`, `completedirspeed`, `internetbandwidth`), network probes (`localipv4`, `publicipv4`, `ipv6`, `dnslookup`), `new_release`/`new_rel_url` (no version check), and `cache_articles`/`cache_bytes` (no article cache).** — Clients read these only for display.
- **Paths received over the API are confined: `status&name=delete_orphan`/`add_orphan` accept only a single folder name inside the incomplete folder; history file deletion resolves symlinks and `..` first, then deletes only paths strictly inside the incomplete or complete folder.** — Path-traversal safety.
- **The end-of-job email's script exit code is read from the `Script` stage line that post-processing records (`Exit(N): ...`).** — `PostOutcome` does not carry the code.

## fenzbd-testkit

- **Test releases are synthetic and deterministic: payload files, optionally packed (stored RAR, 7z, zip), with par2 recovery data, yEnc articles and an NZB, loaded into mock NNTP servers with chosen articles missing. `TestApp` runs the whole application in-process on an ephemeral port with a temp home and a generated `sabnzbd.ini`.** — Exercises the real pipeline without Usenet access or checked-in binary fixtures.
- **RAR tests need `unrar` and are skipped when `FENZBD_SKIP_UNRAR_TESTS` is set; CI installs `unrar` and refuses the skip.** — The RAR pipeline must run in CI.
- **The testkit is a dev-dependency only and is never linked into the shipped binary.** — Fixture code stays out of releases.
