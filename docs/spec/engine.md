# SABnzbd download-engine behavioural spec

> Written in our own words from reading SABnzbd's behaviour. `file:line` references point into the
> SABnzbd source tree used for comparison and are kept for traceability only; no SABnzbd code is
> reproduced here, and fenzbd contains none.

Source root: `sabnzbd/` of the reference tree. Line numbers cite the reference snapshot (`nzb/object.py` = `O`, `nzb/file.py` = `F`, `nzb/article.py` = `A`, `nzbparser.py` = `P`, `nzbqueue.py` = `Q`, `downloader.py` = `D`, `newswrapper.py` = `N`, `decoder.py` = `DEC`, `assembler.py` = `ASM`, `articlecache.py` = `AC`, `bpsmeter.py` = `BPS`, `par2file.py` = `PAR`, `misc.py` = `M`, `filesystem.py` = `FS`, `constants.py` = `C`).

IMPORTANT LIMITS OF THIS SPEC
- yEnc/UU line decoding, CRC32 calculation, NNTP response framing (dot-unstuffing, `.` terminator, line splitting, header/body split), per-block CRCs and the streaming FileWriter live in the C extension `sabctools` which is NOT in the reference tree. Section 6 and 5.4 give what the Python side requires of it plus the standard yEnc rules to implement.
- Behaviour that depends on `cfg.*` is listed with the default value (cfg.py lines in section 12).

---------------------------------------------------------------------------
## 1. NZB parsing

### 1.1 Entry points (P:60-378)
- `add_nzbfile(nzbfile, pp, script, cat, catdir, priority=DEFAULT(-100), nzbname, nzo_info, url, keep, reuse, password, nzo_id, dup_check=True)` (P:60). First sanitises cat/pp/script via `cat_pp_script_sanitizer` (M:240): cat "" or "none" (case-insens.) -> None ("*" and "Default" are valid); pp "", "-1", "none" -> None, otherwise must be in {0,1,2,3} else None; script falsy or "default" -> None.
- Input is either a path string (queue repair/local; `keep` defaults True; backslashes replaced by "/" on non-Windows) or an upload (copied to temp file with the original extension; `keep` defaults False). P:82-112.
- Dispatch on filename extension: `.zip .rar .7z` (VALID_ARCHIVES, C) -> `process_nzb_archive_file`; everything else -> `process_single_nzb`. Note: `.gz`/`.bz2` go to single path.
- Return value `(AddNzbFileResult, [nzo_ids])`. Results: OK, ERROR, RETRY (file unreadable), NO_FILES_FOUND (empty/malformed/archive without nzb), PREQUEUE_REJECTED.

### 1.2 Single NZB (P:277-378)
- Sniff the first 2 bytes (not the extension): `1f 8b` -> gzip (filename `.nzb.gz` -> `.nzb`); `BZ` -> bz2 (`.nzb.bz2` -> `.nzb`); else plain. OSError -> RETRY.
- `name_to_cat(filename, catdir)` (M:266): if no cat was given and filename starts with `{{`, cat = text between `{{` and `}}` (needs index >2, stripped) and filename = remainder stripped. Used for category-in-filename.
- If no `nzbname`, `nzbname = get_filename(filename)` (basename; protects an embedded password from sanitising).
- Exceptions from `NzbObject(...)`: `NzbEmpty` -> NO_FILES_FOUND; `NzbRejected` (duplicate discard) -> ERROR; `NzbPreQueueRejected` -> PREQUEUE_REJECTED; `NzbRejectToHistory(nzo)` -> `NzbQueue.fail_to_history(nzo)` and id appended (result stays OK); any other -> ERROR (logged).
- On success `NzbQueue.add(nzo, quiet=bool(reuse))`. The source file is removed unless `keep`, only when result in {ERROR, OK}.

### 1.3 Archives (P:152-274)
- Opened with zipfile / rarfile / 7z (in that order); not an archive -> ERROR; open exception -> RETRY.
- Counts members whose lowercased name ends `.nzb`; zero -> NO_FILES_FOUND (status stays). If count != 1, `nzbname` is dropped (a custom name only applies when exactly one NZB inside). Each NZB member is parsed independently (`NzbObject(name=basename-of-member, nzb_fp=...)`); `nzo_id` reuse only for the first. Rejections as in 1.2 (NzbEmpty/Rejected/PreQueueRejected swallowed). All added jobs are queued with `save=False`, then ONE `NzbQueue.save(added_nzos)`. Archive removed unless keep. If no ids at all -> NO_FILES_FOUND.

### 1.4 The XML parser: `nzbfile_parser(full_nzb_path, nzo)` (P:381-505)
Always reads the gzip-compressed copy stored in the job admin dir (`save_compressed`, O:427) via streaming `iterparse`.
- Namespace stripped from each tag (`}` partition). Tag compare is lower-cased for `head` and `file`.
- `<head>`: for each `<meta type="X">text</meta>` with a type and non-empty text, append text to `nzo.meta[X]` (list; repeats allowed). Element cleared.
- `<file subject= date=>`:
  - name = `subject` attr, or `"unknown"` if missing/empty (P:424-426).
  - date = `int(date)`; on any failure use "now" (`time.time()`) as timestamp (P:429-434).
  - Every `<group>` text appended to `nzo.groups` if not already present (P:437).
  - Segments: for each `<segment bytes= number=>text</segment>` under `<segments>`: article_id = element text (NOT stripped), size=int(bytes), partnum=int(number). Any exception (missing attr/non-int) silently skips the segment.
    - md5sum (job-level, for duplicate detection) updated with `utob(article_id)` for EVERY successfully-parsed segment, including skipped dupes/bad sizes (P:452) — order is document order across the whole NZB; final `md5sum.hexdigest()` -> `nzo.md5sum`.
    - Duplicate partnum: if id differs -> log + `increase_bad_articles_counter("duplicate_articles")` (counts as bad_articles++); if same id -> just skipped. First occurrence wins.
    - Size sanity: `size <= 0 or size >= 2**23` (8 MiB) -> skipped, `increase_bad_articles_counter("bad_articles")`.
    - Else stored `raw_article_db[partnum] = (id, size)`; `file_bytes += size`.
  - Files with no valid articles are skipped. Articles are sorted by part number (numbers need not be contiguous or start at 1).
  - `NzbFile(file_date, name, sorted_articles, file_bytes, nzo)`; `SkippedNzbFile` (duplicate file or admin-id failure) -> `skipped_files++`, continue. Otherwise `nzo.add_nzf(nzf)`; `valid_files++`; `avg_age_sum += file_timestamp`.
- Final: `nr_files = max(1, valid_files)`; `nzo.avg_stamp = avg_age_sum/nr_files`; `nzo.avg_date = fromtimestamp(avg_stamp)`; warn if skipped.
- Any exception from the parser (malformed XML mid-way): NzbObject sets `incomplete=True`; if `cfg.allow_incomplete_nzb` (default False) the job is paused (files parsed so far kept), else purge and raise `NzbEmpty` (O:430-440). Elements are processed as they close, so files before the error are retained in the allow-incomplete case.
- Meta tags used: `password` (first one becomes `nzo.password` if none explicit, O:480; all are candidate passwords, M:1259), `category` (O:459-463, first one that `cat_convert`s to a user category), `propername/episodename/year/failure/details/more_info` copied to `nzo_info` if unset (NZO_INFO_FROM_META C:~190; O:574-576). `name` meta is NOT used for naming.

### 1.5 NzbFile construction (F:84-144)
- `filename = sanitize_filename(subject_name_extractor(subject))` (F:93).
  - Subject to file name (M:2034, pattern at M:113): the text of the first double-quote pair whose content is not blank (any extension or none; doubled quotes are fine); otherwise the first token that reads like `name.ext`: a run of word characters and `-+()' .,`, possibly containing `[...]` groups (which may also hold `/`), ending in a dot and 2-4 ASCII letters/digits at a word boundary, starting at a word boundary, longest at the earliest start; otherwise the whole subject. Result trimmed.
  - `sanitize_filename` (FS:224-296): NFC-normalise; strip; replace `\0` and `/` with `_` (plus `\ / < > ? * | " :` when Windows or `sanitize_safe`; `:` on macOS); Windows reserved devices handled when Windows/sanitize_safe; empty -> "unknown"; if byte length > `DEF_FILE_MAX`(245) truncate basename keeping extension (ext limited to DEX_FILE_EXTENSION_MAX); `.PAR2` ext lowercased. With `allow_subdirs=True` (used later when naming from par2) each `/`-separated part is sanitised, `""`/`"."`/`".."`/admin-folder parts dropped, empty -> "unknown".
- First article is added to `decodetable` immediately with `lowest_partnum=True`. `if self in nzo.files` -> `SkippedNzbFile` ("File occurred twice").
  - `NzbFile.__eq__` (F:448-460): equal if (`bytes` equal OR number of articles equal) AND (first article ids equal when both have articles; else filenames equal). `__hash__` = identity.
- `nzf_id = get_new_id("nzf", admin_path)`; failure -> SkippedNzbFile. Remaining articles (after the first) are pickled to disk (`save_data(raw_article_db, nzf_id)`) and loaded lazily with `finish_import()` (F:160-172) — only needed for memory; a Rust impl may keep all in memory but must preserve semantics "first article per file is available first".
- `add_nzf` (O:591-608): append to `files`, `files_table[nzf_id]`, `bytes += nzf.bytes`; first article appended to `nzo.first_articles` and `first_articles_count++`; if `".par2"` in lower-cased filename -> `bytes_par2 += nzf.bytes`.

### 1.6 Job naming (O:224-280, M:1990)
Order in `NzbObject.__init__`:
1. `work_name = filename` (the nzb file name); if `nzbname` given then `final_name = work_name = nzbname`.
2. Password: explicit `password` arg wins. Else `work_name, password = scan_password(work_name)`; if still none, `scan_password(basename(filename))` password only.
3. `final_name = work_name.strip()`; `work_name = create_work_name(work_name)` = `sanitize_foldername(strip_extensions(sanitize_foldername(name)))`; strip_extensions repeatedly removes `.nzb .par .par2` (case-insens.). Unless `futuretype`, `final_name = work_name`.
4. Space/underscore/dot replacement of `final_name` only (`replace_spaces`, `replace_underscores`, `replace_dots`, default off) (O:393-401).
5. `download_path = <download_dir>/<work_name>` made unique (`get_unique_dir`, create); `work_name` re-set to the directory basename (so collisions get a suffix). Admin dir `<download_path>/__ADMIN__` (JOB_ADMIN).
6. `sanitize_foldername` (FS:298): NFC; strip; replace `\0 / :` `"` (and Windows set if Windows/sanitize_safe) with `_`; truncate to `max_foldername_length` bytes (default 246); strip trailing dots/spaces repeatedly; empty -> "unknown".

`scan_password(name)` (M:1990-2031):
- Names containing `http://` or `https://` are returned unchanged with no password.
- Trailing `.nzb`, `.par` and `.par2` are removed (repeatedly, any case).
- Markers: the first `/` (ignored when it is the first character), the first `{{` that is not at the very start, the last `}}`, and the first `password=`.
- Notations, tried in order; the first that leaves a non-blank name (after trimming dots and spaces) wins:
  1. `name / secret`: the first slash, with a space on each side, before any `{{`, in a name without `password=`. The password starts after the space following the slash.
  2. `name/secret` under the same conditions.
  3. `name password=secret` (the keyword not at position 0).
  4. `name{{secret}}`: from the `{{` to the last `}}`, which must come after it.
  5. `name/secret` with the first slash anywhere after position 0.
- Otherwise the (suffix-stripped) name is returned with no password. Passwords are returned as written.
- `set_final_name_and_scan_password(name, password=None)` (O:1159): explicit pw overrides, else scan; `final_name = sanitize_foldername(name)`; saves job.
- `final_name_with_password` = `"%s / %s"`.

### 1.7 Category/priority/pp resolution after parsing (O:459-540)
- cat None -> first `meta["category"]` that `cat_convert`s; then first group that converts. `cat_convert` (M:387): match indexer patterns (`newzbin` field of user categories, wildcard, anchored, case-insens.), then exact name (case-insens.), then `cat.startswith(ucat)`; else None.
- On reuse (retry) cat/pp/script come from saved attribs (O:1779) and `final_name/priority/url/password` re-applied.
- `cat_to_opts(cat, pp, script, priority)` (M:278): unknown/""/"none"/"default" cat -> "*". Explicit pp/script/priority win; else category value; empty/"Default" falls to the `*` category; priority `DEFAULT(-100)` falls to category then `*`.
- pre-queue script may override name/pp/cat/priority/script/group, can reject (accept<1 -> NzbPreQueueRejected; accept==2 -> NzbRejectToHistory). Explicit add-time pp/script/priority outrank category-derived values from the script (O:493-501).
- `priority == PAUSED(-2)` -> `pause()` then `set_stateless_priority(cat)` (first of category/default priority that is not PAUSED/FORCE, else NORMAL) (O:538-540, 1103).
- `size_limit` (default "0" = off): if `not reuse and abs(limit) > 0.5 and bytes > limit` -> pause, `oversized=True`, priority = LOW (O:543-548).
- Unwanted extensions (`action_on_unwanted_extensions` 0=off,1=pause,2=abort-to-history) scan of NZB filenames (O:553-565).
- Propagation delay (O:483-486): `cfg.propagation_delay` minutes (default 0). If `avg_stamp + delay*60 > now` then `nzo.propagation_delay = that timestamp` (job not served until then; see 3.5). `propagation_delay_left` = `int((ts-now)/60+0.5)` minutes, clears itself when passed (O:1061).
- `save_timeout = max(120, min(6.0*bytes/GIGI, 300.0))` (O:580).

---------------------------------------------------------------------------
## 2. Job model

### 2.1 Fields (NzbObjectSaver O:160-218, init O:242-380)
Persisted: filename, work_name, final_name, bytes, bytes_downloaded, bytes_tried, bytes_missing, bytes_par2, repair, unpack, delete, script, cat, url, groups, avg_date, propagation_delay, md5of16k {hash16k bytes -> filename}, extrapars {setname: [nzf]}, par2packs {setname: {filename: FilePar2Info}}, files (ordered download list), files_table {nzf_id: nzf}, finished_files, status, avg_bps_freq, avg_bps_total, priority, saved_articles (set), nzo_id, futuretype, removed_from_queue, action_line, unpack_info {stage: [msgs]}, fail_msg, nzo_info, custom_name, password, correct_password, next_save, save_timeout, encrypted (0 none, 1 detected, 2 user-resumed, -1 password worked), bad_articles, duplicate, duplicate_key, oversized, precheck, incomplete, reuse, meta, first_articles, first_articles_count, md5sum, download_path, servercount {server_id: bytes}, unwanted_ext (0/1/2), renames {new: original}, time_added (int unix), plus the try-list (set of server ids).
Transient: lock (RLock), avg_stamp, direct_unpacker, par2_sessions, par2_rewritten, next_prospective_add, to_be_removed, pp_active, url_wait, url_tries, filenames (reserved filenames set, rebuilt from nzfs with filepath on load O:1971-1975).
Derived: `pp` = `opts_to_pp(repair, unpack, delete)` (delete->3, unpack->2, repair->1, else 0; M:326); `pp_to_opts` (M:313): 0=(F,F,F),1=(T,F,F),2=(T,T,F),3+/other=(T,T,T). `remaining = bytes - bytes_tried`. `pp_or_finished` = `pp_active or status in (COMPLETED, DELETED, FAILED)`.
NzbFile fields (F:52-75): date, filename, filename_checked, filepath, type ("yenc"/"uu"/None), is_par2, vol, blocks, setname, articles {Article} (outstanding), decodetable [Article] (all, ordered), bytes, bytes_left, nzf_id, deleted, import_finished, crc32, assembled, direct_written (starts True), md5of16k, file_size (known final size, from par2 else yEnc), transient assembler_next_index, preallocated, lock, file_lock.
Article fields (A:100-142): article (message-id without `<>`), art_id (cache filename), bytes, lowest_partnum, decoded, data_begin, data_size, decoded_size, on_disk, failed, crc32, block_size, block_crcs; transient fetcher (Server or None), fetcher_priority, tries.

### 2.2 Statuses (C:192-210) and transitions
Queue: `Queued` (default), `Checking` (precheck), `Downloading` (display), `Fetching`/`Grabbing` (URL), `Paused`, `Propagating` (display only), `Deleted`. PP: Completed, Extracting, Failed, Moving, QuickCheck, Repairing, Running, Verifying.
- New job: `Queued`; if `cfg.pre_check` (default False) and not reuse -> `Checking` (O:352-355).
- `pause()`: status=Paused; persists if it has id and not removed (O:1182). `resume()` (O:1188): status=Queued; `encrypted>0 -> 2`; clears oversized, incomplete; `unwanted_ext -> 2`; `duplicate -> DUPLICATE_IGNORED`.
- Auto-pause causes: PAUSED_PRIORITY at add; oversized; duplicate pause/alternative; unwanted extension=1; encrypted RAR with `pause_on_pwrar==1` (default 1; ==0 or other -> abort with fail_msg "Aborted, encryption detected" + `end_job`; ASM:573-585); incomplete NZB with allow_incomplete; broken admin import (O:1464); scheduler pause-by-priority (3.4).
- `NzbQueue.remove(cleanup=True)`: status Deleted, purge data.
- `end_job` (Q:757): if not removed_from_queue: set removed_from_queue=True; if precheck: save, and if no `fail_msg` -> `send_back` (re-parse stored NZB with `reuse=download_path`, same nzo_id, placed at old queue position, `precheck` off in the new object, `reuse=None` afterwards) and return; else fall through to PP. Otherwise `Assembler.process(nzo)` -> assembler thread removes from queue (no cleanup) and hands to PostProcessor.

### 2.3 Priorities (C:142-149; O:1078-1118; Q:617-681)
Values: REPAIR=3, FORCE=2, HIGH=1, NORMAL=0, LOW=-1, PAUSED=-2, STOP=-4, DEFAULT=-100. `set_priority(v)`: ""/None -> DEFAULT; int-convertible and one of the 8 values -> itself; otherwise NORMAL. Interface labels (C:~150): Force, Repair, High, Normal, DEFAULT->Normal, Low.
- DEFAULT means "ask the category", resolved via `cat_to_opts` (falls back to `*`) before queueing, so a queued job normally never holds -100.
- FORCE: downloads even when downloader paused or job paused? Job paused still skipped in `write()` (N:470-471 only lets FORCE through when status is Paused if `priority is FORCE`), propagation delay ignored (label O:1147, Q:703-707), duplicate status cleared (O:1903), `has_forced_jobs` keeps downloader running while globally paused (Q:683).
- REPAIR: highest queue priority, used for repair jobs; skips duplicate check (O:445).
- STOP: setting priority to STOP via `__set_priority` ends the job immediately (`end_job`) (Q:627).
- PAUSED as a priority: pauses at add; `__set_priority` with a priority for which `Scheduler.analyse(False, prio)` is true while status in {Checking,Downloading,Queued} -> Paused; changing priority of a Paused job -> Queued (Q:642-650).
- Scheduler per-priority pause (`pause_all_low/normal/high`, scheduler.py:296-306): `analyse(priority=P)` returns the flag for LOW/NORMAL/HIGH, False otherwise; consulted when adding to queue (Q:360).

### 2.4 PP levels, duplicate modes
- pp: 0 none, 1 Repair, 2 +Unpack, 3 +Delete (C PP_LOOKUP).
- Duplicate detection (O:1848-1935, `cfg.no_dupes` default 0, `no_smart_dupes` default 0; values 0=off,1=discard,2=pause,3=fail to history,4=tag):
  - Skipped when both off; on repeat analysis clears status/key.
  - `no_dupes`: duplicate if `final_name` (case-insens.) or `md5sum` matches a job in history (DB) or in queue/post-proc queue (skipping jobs already flagged duplicate). `backup_for_duplicates` (default False) also checks the NZB backup dir by filename (not on repeat).
  - Smart: only if not already dup. `duplicate_key` (O:1821): `sorting.BasicAnalyzer(final_name)`; only types tv/movie/date; key = `title` (+ `season_num/episode_num` for tv, + `year/month/day` for date), `/`-joined, lower-case; "proper" appended if `is_proper()` and `dupes_propercheck` (default True). Checked vs history and queue.
  - Status precedence: SMART_DUPLICATE_ALTERNATIVE (in queue) > DUPLICATE_ALTERNATIVE > SMART_DUPLICATE (history) > DUPLICATE. Statuses are strings in `DuplicateStatus` (C:~213: Duplicate, Duplicate Alternative, Smart Duplicate, Smart Duplicate Alternative, plus DUPLICATE_IGNORED).
  - Not checked for future (URL) jobs without custom name, REPAIR priority, or reuse.
  - `handle_duplicate_action` (O:1900): FORCE priority clears the flag. DUPLICATE/SMART with action 1 -> purge + `NzbRejected`; 3 -> `NzbRejectToHistory("Duplicate NZB")`; 2 -> pause; else tag only. Alternatives (queue dupes) pause unless action==4.
  - On job finish/removal `handle_duplicate_alternatives` (Q:985): on failure the next matching alternative (name, md5 or key match) is resumed (unless tag-only) and its flag cleared; on success alternatives are discarded (1), failed (3), or relabelled DUPLICATE/SMART (2/4) (only first match for the relabel branch).

### 2.5 File ordering (F:373-415, O:620-651)
Files are ordered, comparing lower-cased names:
- First the par2 index files (`.par2` without `.vol` in the name), last the par2 recovery volumes.
- In between, the payload grouped by release: archive pieces (`.rar`, `.partN.rar`, `.r00`-`.v99`, and numbered `.001`/`.0001` pieces; RAR_RE at FS:585) are grouped by the name before that suffix, with the plain `.rar` volume first and the other pieces after it; non-archive files group under their name without extension and follow the archive pieces of the same group. Within a slot, by name. (A `.partN.rar` volume counts as a later piece, so those sort by name.)
- If `cfg.unwanted_extensions` non-empty: after sorting, move the last RAR (by position) to immediately after the first RAR (index firstrarpos+1) when two or more RARs exist; note `firstrarpos` starts 0 and uses "0 means unset" (O:626-651).
- Re-sorted after par2/yEnc rename info (`verify_all_filenames_and_resort`, O:1595) and on retry import.
- Article download order within a job: all `first_articles` first (one per file, in `first_articles` list order, which is NZB document order not sorted order), then files in `files` order, each file's articles in dict insertion order (= part order) (O:1432-1484).

### 2.6 Par2 detection and handling
- Names: `analyse_par2(name, filepath=None, size=0, blocksize=0)` (PAR:112): regex `(.*)\.vol(\d*)[+\-](\d*)\.par2` (case-insens.). If match with group(2) non-empty -> `(setname=group1, vol=int(g2), blocks=int(g3))` (`volXXX+YY.par2` = start+count). Single number form (`.vol-01.par2`/`.vol01-.par2` empty g2) -> setname g1, vol=int(g3), blocks counted from file content or `size // (blocksize+68)`. No match -> setname = basename(name).strip(), vol 0, blocks = count of `PAR 2.0\0RecvSlic` markers in file when `filepath` given (else 0).
- Signature: `is_par2_file` = first 8 bytes `PAR2\0PKT` (PAR:100). Detection happens at file completion in the assembler (ASM:381-388): rar check first (`rarfile.is_rarfile`) else par2 -> `nzo.handle_par2(nzf, filepath)`.
- `has_par2_in_filename` = `.par2` substring (case-insens.) — used for `bytes_par2`.
- `handle_par2` (O:696-748): remove from extrapars; re-analyse; `set_par2`; `parse_par2_file(filepath, nzo.md5of16k)`. If parsed OK (set_id and table non-empty): if the pack is new (compares by dict equality) -> if setname already a key, use set_id (hex) as setname; replace `par2packs` dict atomically; apply par2 file sizes to all files/finished files; `postpone_pars(setname)`. If the identical pack exists, find its setname and relabel. Register in `extrapars[setname]`. If parse failed and `repair` -> `promote_par2(nzf)`. If the file does not have `.par2` extension (obfuscated par2) rename on disk to unique `<setname>.par2` and record rename.
- `postpone_pars(parset)` (O:663): for each file still in `files`, re-analyse name (blocksize from existing pack); if `setname` and `block` nonzero and `parset.lower()==setname.lower()` -> mark par2; **if `repair` and not (`enable_all_par` and not `enable_par_cleanup`)** move to `extrapars[parset]` and remove from `files`, `bytes_tried += bytes_left` (counts as done). Sort each extrapars set by `blocks`. Then `verify_all_filenames_and_resort`. Defaults: enable_all_par False, enable_par_cleanup True => with repair on, vol files are postponed and only fetched on demand. Header-only (first-article) fetches of all files still happen so names/md5of16k are harvested.
- Extra par2 on damage (`prospective_add`, O:1261): called when a non-par2 file completes with `bytes_left > 0` and not precheck (if `extrapars` non-empty), and also (rate-limited to once per `PROSPECTIVE_ADD_INTERVAL`=1.0s, monotonic) on every failed article (O:932-939). Per set: `needed = blocks_destroyed(set)` (block geometry from par2 + crc-covered article byte ranges; `uncovered_blocks` PAR:69) else `bad_articles`; plus `lost_blocks` for still-downloading files (F:219-253: in-place layout -> exact blocks per failed article; otherwise each run of failed articles: `ceil(sum(bytes)/blocksize)+1`, capped at blockcount); if damage unmapped to any set, `needed=max(needed,bad_articles)`. `blocks_have` = sum of blocks of extrapars already completed/queued; add `add_parfile` (insert at index 0 of `files`, reset try lists, `bytes_tried -= bytes_left`) in ascending `blocks` order until `blocks_have >= needed`. Resets job try-list.
- `get_extra_blocks(setname, needed)` (O:838): used by the repair stage; consider sets equal or `difflib ratio > 0.85`; skip completed; sort ascending by blocks; only if total available >= needed add files until enough; return added block count (0 if impossible).
- `promote_par2` (O:751): on a broken/missing par2, adds the next extrapar of the same set (postponing first if set unknown).
- Broken par2 in `register_article` (Q:738-741): if file has no `type` (could not be decoded at all) and its name contains `.par2` -> `promote_par2`; if promoted, job is not considered done.
- Par2 file packet parsing (PAR:168-365): scan for `PAR2\0PKT` magic (chunked 64 KiB with carry); header: 8 magic, 8 LE length (multiple of 4, >=64, fits in remaining file), 16 md5 of packet (md5 over type+set id... i.e. bytes after the md5 field: 16 set id + 16 type + body), 16 set id, 16 type. Recovery slice packets (`PAR 2.0\0RecvSlic`) skipped unread. Packet md5 mismatch -> resync one byte after header start. Only packets of the first-seen recovery set id are used. Duplicate packets (same md5) skipped; for files > `SCAN_LIMIT`(10 MiB), parsing stops at first repeat once all FileDesc/IFSC/Main collected. Packets used: FileDesc (type `PAR 2.0\0FileDesc`): file id [32:48], full hash [48:64], hash16k [64:80], size LE u64 [80:88], name [88:] stripped `\0` (`correct_unknown_encoding`); UniFileN (`PAR 2.0\0UniFileN`): file id + UTF-16LE name (NFC), takes precedence; Main: slice size u64 [32:40], file count u32 [40:44]; IFSC: per file list of (16B md5, u32 crc) per slice; Creator logged only. Files need IFSC + Main to be entered into the table. `filehash` (whole-file crc32) is combined from per-slice crcs with `crc32_multiply/xpow8n/zero_unpad/combine` (tail slice padded). Block geometry set only if `len(crcs) == ceil(filesize/slice)`. Table keyed by filename, sorted by filename. `md5of16k[hash16k] = filename`; if a hash16k is already mapped to a different name it is a duplicate: marked `has_duplicate` and removed from md5of16k at the end (no rename for ambiguous hashes). Exception -> empty table, set_id None.
- Filename extraction ("verify_nzf_filename", O:1554-1592): invoked from `Assembler.prepare_filepath` (F:296) and from decode when the article carries a filename, and for all files when all first articles are done (O:909-913) if `md5of16k` known. Rules in order: (1) already `filename_checked` -> return; filepath already set -> return; (2) if `nzf.md5of16k` (hash of first 16384 decoded bytes of the first article; `hashlib.md5(data[:16384])`) and job has md5of16k table: match -> rename to par2 name (`renamed_file`, `apply_par2_file_size`), set `filename_checked=True`; no match -> `filename_checked=True` (do not check again); (3) else fallback to yEnc/uu header name if: it differs from current, is not obfuscated (`is_probably_obfuscated`, deobfuscate_filenames.py:109, see 2.7), and the current filename does NOT contain `.par2`. (Fallback does not set `filename_checked`.)
- Filepath fixation (`prepare_filepath`, F:296-310): only after the first article of the file is processed (not in `nzo.first_articles`); under nzo lock calls verify, then `sanitize_filename(filename, allow_subdirs=True)` and `get_unique_filepath` (O:1638): collisions with `nzo.filenames` or an existing path get `.N` inserted before the extension (N from 1); subdir created; refuse paths outside job dir or into admin dir.
- File size: `nzf.file_size` = `par2_file_size(filename)` (size from par2) else yEnc `=ybegin size` (DEC:253-256); `apply_par2_file_size` updates after rename (F:205-217, no-op once assembled).

### 2.7 Obfuscated-name heuristic (deobfuscate_filenames.py:109-174), used during download
Judges the file name without directory and extension. Machine-made (obfuscated): exactly 32 lower-case hex digits; 40 or more characters that are all lower-case hex or dots; a run of at least 30 lower-case hex digits together with at least two `[word]` tags; or a name starting with `abc.xyz`. Otherwise the name counts as readable when it shows word structure: at least two upper- and two lower-case letters plus a separator (space, dot, underscore); or three or more separators; or four or more letters, four or more digits and a separator; or a leading capital followed by more than two lower-case letters with at most one capital per four lower-case letters. Everything else is treated as obfuscated. Post-download deobfuscation is a post-processing step (postproc spec §4).

### 2.8 Availability / hopeless logic
- Counters: `bad_articles` (non-recoverable events: bad yEnc, dupes, bad size, missing) incremented by `increase_bad_articles_counter(type)` (O:1424) which also bumps `nzo_info[type]` where type in `bad_articles|missing_articles|duplicate_articles`. Must be called BEFORE `register_article`.
- `MAX_BAD_ARTICLES = 5` (C:94). `req_completion_rate` default 100.2 (range 100..200), `fail_hopeless_jobs` default True, `fast_fail` default True.
- `remove_article(article, success)` (O:883-954), locked, returns `(file_done, post_done)`:
  1. `if nzf in files: bytes_tried += article.bytes` (postponed par2 files don't count).
  2. fail: `bytes_missing += bytes` only for non-par2 nzf; if `bad_articles > MAX_BAD_ARTICLES` abort direct unpacker. success: `bytes_downloaded += bytes`.
  3. If article is `lowest_partnum` and in `first_articles`: remove it; when list empties: if `md5of16k` known -> `verify_all_filenames_and_resort`; if `fail_hopeless_jobs and fast_fail` -> `check_first_article_availability`: not reuse, `bad_articles and first_articles_count >= 10 and bad_articles/first_articles_count >= 0.8` -> hopeless.
  4. `file_done = nzf.remove_article(article, success)`: pops from `articles`; success -> `bytes_left -= bytes`; failure -> `article.failed=True`; returns True iff `import_finished and not articles`.
  5. file_done -> `remove_nzf` (moves file to `finished_files`, sets `import_finished=True`, `deleted=True`; returns True if `files` now empty); if `nzf.bytes_left and not is_par2 and not precheck`: `prospective_add` if extrapars; and if still can succeed and not reuse and `fail_hopeless_jobs`: hopeless if `blocks_beyond_recovery()` (O:817: for any set, destroyed blocks > total recovery blocks in the NZB for that set incl. extrapars).
  6. Else (file not done) failed article with extrapars and not precheck -> rate-limited prospective_add.
  7. If `not success and can_succeed and not reuse and fail_hopeless_jobs`: `check_availability_ratio()` (O:1327): `req = req_completion_rate`; if `bytes > bytes_par2`: `ratio = 100*(bytes - bytes_missing)/(bytes - bytes_par2)` else ratio=req; if `bad_articles <= 5` -> ok; else ok iff `ratio >= req`. (With default 100.2 any missing non-par2 byte beyond 5 bad articles fails the job, as par2 blocks are not counted.)
  8. If hopeless: `fail_msg = "Aborted, cannot be completed - https://sabnzbd.org/not-complete"`, set_unpack_info("Download", fail_msg), return `(True, True)` => job ends (goes to PP as failed). Else return `(file_done, not self.files)`.
- Precheck mode (`Checking`): article requests use STAT (or HEAD fallback) instead of BODY (N:235-239); nothing is assembled (`if not nzo.precheck: Assembler.process`, Q:734); the job ends with `send_back` when all articles tried and `fail_msg` empty.

### 2.9 File-level move operations (O:1486-1552, 1801-1819)
`move_up_bulk/down_bulk` (swap each selected nzf with neighbour unless neighbour also selected; processed top-first/bottom-first), `move_top_bulk/bottom_bulk` (repeat up/down until selected occupy positions `0..k-1` / `n-k..n-1`). `cleanup_nzf_ids` drops ids not in `files`. Queue-level wrappers repeat `size` times (Q:551-571).

### 2.10 Persistence of the job
`save_to_disk` (O:1765): writes attribs file (cat, pp, script, priority, final_name, password, url) and pickles the whole nzo to `__ADMIN__/SABnzbd_nzo` (NZO_FILE) if it has an id and not removed. On restart `reset_lost_articles` (O:1203) re-queues decoded-but-neither-written-nor-saved articles (`decoded=False`, crc cleared, `bytes_left/bytes_downloaded/bytes_tried` adjusted). `check_existing_files` (O:956-1051) on retry (`reuse`): match existing files in the job dir (substring of NZB filename or via renames) -> mark all articles `on_disk` and finish the nzf (bytes_tried/bytes_downloaded += bytes) or, with a saved on-disk bitmap (`direct_write`), finish only the articles marked; leftover files become synthetic finished nzfs; par2 files re-handled.

---------------------------------------------------------------------------
## 3. Queue (nzbqueue.py)

### 3.1 Data
`__nzo_list` (ordered list, THE priority order) and `__nzo_table` (id -> nzo). nzo_id = `str(uuid4())` assigned in `add` if absent (Q:348). Lock decorator `NzbQueueLocker` serialises mutators.

### 3.2 Insert / ordering
- `add(nzo, save=True, quiet=False)` (Q:345): if no files and not futuretype -> `end_job` immediately (returns id). Else `reset_try_list`, `removed_from_queue=False`, if `Scheduler.analyse(False, priority)` -> status Paused; register; `__insert_in_priority_order`; save job+queue if `save`; notification unless quiet/FETCHING; if not quiet and `auto_sort` setting "field direction" -> `sort_queue`.
- `__insert_in_priority_order` (Q:674): `bisect_right` on `-priority`, i.e. insert at the END of the group with the same priority; higher priority numbers first (REPAIR 3 > FORCE 2 > HIGH 1 > NORMAL 0 > LOW -1 ...). Returns position.
- `set_priority(ids, prio)` -> `__set_priority` (Q:617): int-convert; STOP -> `end_job`; no-op if same priority (returns its position); else `nzo.set_priority`, paused-by-scheduler / paused->queued rule (2.3), `save_to_disk`, remove from list and reinsert by priority (back of its new group). Returns new position or -1 on any exception.
- `change_cat(ids, cat)`: `cat_to_opts(cat)` -> sets cat/script, `set_pp(pp)`, `set_priority([id], prio)` (so category priority applies), aborts direct unpack. `change_opts` -> `set_pp`; `change_script` (valid script or None); `change_name(id, name, password)`: aborts direct unpack; for non-future jobs -> `set_final_name_and_scan_password`; future: reset url wait.
- `switch(id1, id2)` (Q:496): id2 may be a list index (int). Returns `(-1, 0)` if missing/same. Priority adjust of nzo1: if (nzo2.prio != nzo1.prio and nzo3.prio != nzo1.prio) or nzo2.prio > nzo1.prio, then `nzo1.priority = nzo2.priority` where nzo3 = the job at list index `i+1` (i = the int index given; if exception e.g. id2 not an index, `nzo1.priority = nzo2.priority`). Then remove nzo1 from list and insert it at nzo2's former index (so it takes nzo2's place; nzo2 shifts). Returns `(new_index, nzo1.priority)`.
- `sort_queue(field, direction)` (Q:573): fields `name` (final_name lower), `size|bytes`, `avg_age` (reverse flipped: oldest first by default), `remaining` (remaining/bytes, 1 if bytes 0), `remaining_bytes`; unknown -> no-op. Stable sort by key (reverse if "desc"), THEN stable sort by priority desc to restore priority grouping. `update_sort_order` re-sorts when auto_sort starts with "remaining".
- File moves: see 2.9.

### 3.3 Serving articles to servers
`get_articles(server, servers, fetch_limit)` (Q:696): iterate jobs in list order; a job is eligible if (downloader not paused AND status not in {Paused, Grabbing} AND no propagation delay left) OR priority == FORCE. If server not in the job's try-list: `nzo.get_articles(...)`; if the server's `article_queue` is now non-empty -> stop. If `top_only` (default False) stop after the first eligible job regardless.
`NzbObject.get_articles` (O:1432-1484): (1) first-articles phase: loop `first_articles`, `article.get_article(server, servers)`, append to queue until a None or `fetch_limit`; (2) if queue still empty: iterate `files` in order: skip `deleted`; skip if server in nzf try-list; if `not import_finished`: only the highest-priority active server loads it (`Downloader.highest_server`), others `break`; import failure -> file dropped, job paused; `nzf.get_articles` (loops `articles` in order, `Article.get_article`, stop at `fetch_limit`; if loop finishes without hitting the limit add server to nzf try-list). Stop after the first file that produced any article. (3) if no articles, add server to job try-list.
`Article.get_article(server, servers)` (A:166): None if article has a fetcher or server in its try-list; if `server.priority > fetcher_priority`: for each higher-priority (lower number) server in sorted list, if `active` and not in article's try-list -> set `fetcher_priority` to that server's priority and return None (wait for better server); else `fetcher_priority = server.priority`, `fetcher = server`, `tries += 1`, return article. `_ARTICLE_PREFETCH = 20` per call (D:58).

### 3.4 `register_article(article, success)` (Q:716-755)
- If job `pp_or_finished` or nzf `deleted`: discard (reset article and nzf try-lists, return).
- `remove_article`; if not precheck: if `nzf.type` set -> `Assembler.process(nzo, nzf, file_done, article=article)`.
- If `file_done` and (`post_done` or `next_save is None` or now > next_save): `nzo.save_to_disk()`, `BPSMeter.save()`, `next_save = now + save_timeout`.
- If `post_done`: `set_download_report()` then `end_job`.

### 3.5 Other queue rules
- `actives(grabs)`: non-paused jobs (+ grabbing). `is_empty`: no non-future job with status != Paused. `has_forced_jobs`: FORCE job not Paused/Grabbing (list is priority sorted so stops at first prio < FORCE). `remaining()`: bytes of non-paused jobs. `queue_info` counts a job in totals unless status in {Paused, Checking} (FORCE always counted).
- `pause_on_prio/resume_on_prio/pause_on_cat/resume_on_cat`: mass pause/resume (resume sets status Queued directly, without `resume()` flag resets).
- `stop_idle_jobs` (Q:867; called periodically by the main loop): skip if no active servers; jobs with no files (non-future, not paused/grabbing) -> `end_job`. Stall prevention: if every active server is in a job's try-list: for each nzf with all active servers in try-list, every article whose try-list contains all active servers is failed (`increase_bad_articles_counter("missing_articles")`, `register_article(False)`), then nzf try-list reset; job try-list reset.
- `remove` (Q:380): pops, `removed_from_queue=True`, if cleanup status=Deleted and `purge_data(delete_all_data)`; `remove_multiple` also triggers `handle_duplicate_alternatives(success=False)` and, if no active jobs and `autodisconnect` (default True), `Downloader.disconnect()`. `remove_nzfs`: remove files from a running job; if last file removed: finished_files non-empty -> `end_job` else `remove`; else adjust `bytes`, `bytes_tried -= bytes - bytes_left`, `bytes_par2`.
- `fail_to_history(nzo)`: add if no id, `remove(cleanup=False)`, clear assembler ready bytes, `PostProcessor.process(nzo)`.

### 3.6 Persistence triggers
- `save(None|nzo|list|False)` (Q:252): writes `queue` admin file `(QUEUE_VERSION, [ "<work_name>/<nzo_id>" for non-removed jobs ], [])`; saves each requested nzo (all when None; none when False).
- Called: `add` (save=True), `remove` (save arg), archive batch add, after file completion bookkeeping (nzo only, time-throttled by `next_save`, 2.10/3.4), pause (`nzo.pause` saves itself), priority change, rename. Also BPS meter saved at same points and periodically.
- `read_queue(repair)` (Q:81): 0 = no repair (version mismatch exits), 1 = use queue file + scan incomplete dir for orphans, 2 = ignore queue admin and rebuild from folders. Each id tried as normal job (`NZO_FILE`, then legacy id file) then future job; `reset_lost_articles()` on load; added `save=False, quiet=True`.

---------------------------------------------------------------------------
## 4. Downloader

### 4.1 Server object (D:70-246) and config
Fields: id (`host:port`-style id string), displayname, host, port(119 default), timeout (60, range 20-240), threads (= connections, default 1, 0-500), priority (0-99, default 0, lower = preferred), ssl, ssl_verify (0 none,1 minimal(no hostname check),2 medium (hostname),3 strict (default 3)), ssl_ciphers, required, optional, retention (days -> seconds `int(days*86400)`; 0 = unlimited), username/password, pipelining_requests (default `DEF_PIPELINING_REQUESTS`=2, range 1-20), have_body=True, have_stat=True (flipped on 500 reply), active=True, bad_cons, errormsg, warning, addrinfo (resolved fastest address; False = failed), article_queue (deque prefetched), busy_threads/idle_threads sets of NewsWrapper (one per connection). Servers list sorted by key `"%02d%s" % (priority, displayname.lower())` (D:386). A server is only created if enabled and host, port, threads are all truthy (D:363). Config changes restart the server lazily when idle (`restart` flag, D:619-628).

### 4.2 Server selection and article try-list
- Priority: lower number first. A lower-priority server (higher number) only gets an article when every higher-priority server that is `active` has already been tried for it (A:171-181). `highest_server(me)` (D:519): True if no active server with a lower priority number than `me` precedes it (loop returns True upon reaching a server of equal priority, False when meeting any active server of different priority first).
- Try-list: per article/nzf/nzo `TryList` of servers (frozenset shared). `Article.search_new_server()` (A:195): count `register_server_article_failed(fetcher.id)`; add fetcher to try-list; for each active server not in try-list with `server.priority >= fetcher.priority`: set `tries=0`, `allow_new_fetcher(remove_fetcher_from_try_list=False)` (fetcher None, tries 0, resets nzf and nzo try-lists so others get scanned again) and return True; else log "unavailable on all servers" and return False -> caller counts `missing_articles` (download path, D:572-574) or `bad_articles` (decode path) and calls `register_article(False)`. Note: only servers with equal or lower preference (>= priority number) are considered as the next server; a higher-priority server already skipped because failed is in try-list.
- Required server (`required=True`): connection errors never cause the article to be discarded for this server (retry_article True; tries not capped, N:567); a failing required server schedules `plan_required_server_resume(5)` (pause downloader for 5 minutes via `plan_resume`) rather than being deactivated (D:904-906, scheduler 422).
- Optional server (`optional=True`): if `bad_cons/threads > 0.3` -> deactivate for `_PENALTY_TIMEOUT`(10) minutes, drop all connections, clear addrinfo (D:548-559).
- `no_penalties` (default False): all plan intervals above 1 minute are clamped to `_PENALTY_SHORT`=1 (D:968).
- Retention: in `Server.get_article` (D:182-207): after prefetching, if `server.retention` and `article.nzf.nzo.avg_stamp < now - retention` the article (and all remaining prefetched ones, since prefetch stops after one job) is immediately treated as tried on this server via `Downloader.decode(article)` with no response (-> `search_new_server`, i.e. counted as failed on that server and moved on). `next_article_search = now + 0.5s` when no articles found (`_SERVER_CHECK_DELAY`).
- `Downloader.decode(article, response=None)` (D:565-578): `BPSMeter.register_server_article_tried(fetcher.id)`; if no response, or (`response.bytes_decoded == 0` and not precheck): `search_new_server` else count missing and `register_article(False)`; otherwise hand to decoder (section 6).

### 4.3 Connection handling
- One `NewsWrapper` per configured connection (`threads`). Main loop (`Downloader.run`, D:580-738): each pass for each server (skipped if addrinfo known, no busy threads and `next_article_search > now`): every 0.5s check busy connections for `nntp.error_msg` (reset, bad_connection) or `timeout` expiry (reset "Timed out", warn, bad_connection=True); process `restart`; skip server if no idle connections, no active jobs, shutdown, paused for post-proc, or not `active`. For each idle connection (respecting its backoff `timeout`): if no addrinfo and queue not empty -> `maybe_block_server` + async `request_addrinfo` (get_fastest_addrinfo, IPv6 allowed unless `ipv6_servers` False; failure -> `bad_cons += threads`, addrinfo=False); if `server.get_article(peek=True)` is None -> stop; connected -> `prepare_request` + add to selector; else `init_connect`.
- `force_disconnect` (set by `disconnect()`): resets all connections ("Forcing disconnect", QUIT sent if ready, no wait), clears addrinfo and article queues.
- `select()` timeout 1.0s; ready sockets handed to `receive_threads` workers (default 2; set to 4 if `bandwidth_max > 150M` and default). When nothing selected: `BPSMeter.reset()`, sleep 0.1, wait on `DOWNLOADER_CV` while queue empty / paused / paused_for_postproc (and not shutdown/disconnect/server_restarts).
- `sleep_time` (cfg `downloader_sleep_time` default 10 -> `value*0.0001` s = 1 ms): if BPS < 300 MB/s and max chunk size seen in the last pass * 3 < known max chunk, sleep `sleep_time` (D:694-700).
- Connect (N:589-710): socket created per addrinfo family; connect in separate thread with `server.timeout`; optional bind to `outgoing_nntp_ip`; SSL: context built once per server (`create_default_context`), `ssl_verify<=2` clears VERIFY_X509_STRICT/PARTIAL_CHAIN else sets them; `<=1` no hostname check; `<=0` CERT_NONE; custom ciphers (if "TLS_" present set ciphersuites + "HIGH", else set_ciphers and cap TLS1.2) else `set_ciphers("HIGH")`; `minimum_version` TLS1.2 unless `allow_old_ssl_tls`; SNI = host. After connect socket is non-blocking and registered for READ|WRITE. Connect failure -> `error()` -> message, `reset_nw(bad_connection=True)`.
- Reset (`hard_reset`, N:517-547): return unsent/pending articles to queue (no try counted), unregister socket, close (send `QUIT\r\n` only if `ready`), new decoder/state with generation+1 (stale events dropped via generation check D:759). After reset connection waits `server.timeout` seconds (error) or 5 seconds (`wait=False`) before reuse (N:541-547).
- Article discard (`NewsWrapper.discard`, N:549-574): job removed -> `allow_new_fetcher`; `count_article_try` -> `tries += 1`; if not `retry_article` OR (server not required AND `tries > max_art_tries` (default 3, min 2)) -> treat as missing on this server (`Downloader.decode(article)` no response -> next server or fail) and `tries=0`; else `allow_new_fetcher()` (back in the pool, all servers eligible).

### 4.4 Login failures and penalties (D:848-924, constants D:46-53)
Penalties in minutes: UNKNOWN 3, 502 5, TIMEOUT 10, SHARE 10, TOOMANY 10, PERM 10, SHORT 1, VERYSHORT 0.1.
Triggered from `finish_connect_nw` on `NNTPPermanentError` (codes 400/500/502 on connect/greeting, or login replies other than 281):
1. code 502/400/481/482 and the message reads as a connection-limit complaint (mentions exceeding, connections, too many, threads or a limit, and does not mention downloads, bytes or quota): reset this connection (not counting a try) and `plan_server(server, 10)` (if active) — no block/deactivate here other than that plan (the server is re-init after 10 min).
2. code 502/481/482 and the message mentions simultaneous or multiple IPs: penalty 10, block.
3. codes 381/452/481/482, or 500/502 whose message is about credentials (username, password, invalid, authentication, access denied): penalty 10, block.
4. other 502: penalty 10 when the message is about the account (credits, payment, expiry, exceeded, quota), else 5; block.
5. 400: no message, penalty 0.1, block.
6. else: penalty 3, block.
Action if `block or (penalty and optional)`: required server -> `plan_required_server_resume` and retry article; else `server.deactivate()` (inactive + reset article queue) and `plan_server(server, penalty)` (re-inits server after penalty); connection reset with `retry_article` as set above (for non-required the article is considered failed on this server). Other exceptions during connect: log, `reset_nw(retry_article=False)`.
- `plan_server` keeps a list of timestamps per server; when the first fires `trigger_server` re-inits the server and drops the others; `check_timers` activates servers without non-expired timers; `unblock`/`unblock_all` manually re-enable.
- `bad_cons` reset to 0 and `errormsg/warning` cleared on every successful article (N:316-318).

### 4.5 Speed limit, pause, quota
- Limit: `limit_speed(value)` (D:471): `value` str/int; if it contains "%" or `0 < from_units(value) < 101` -> percentage of `bandwidth_max` (`bandwidth_limit = int(mx*perc/100)`; warns if no max set); else absolute bytes/s (`from_units`, K/M/G/T) with `bandwidth_perc = int(limit/mx*100)` or 100. Empty value -> `speed_set()` from config: `bandwidth_perc` (default 100) of `bandwidth_max`; if either is 0 -> no limit.
- Enforcement (D:817-827): after each read, if `bandwidth_limit` and `BPSMeter.bps + sum_cached_amount > limit`: take `BANDWIDTH_LOCK`, call `BPSMeter.update()`, and sleep 10 ms per loop while `bps > limit`.
- Assembler backpressure (`check_assembler_levels`, every 0.05 s `DOWNLOADER_TICK`): sleep `Assembler.delay()` (ASM:298-323) = 0 while ready-bytes fill <= 50% (`ASSEMBLER_DELAY_FILL`) of cache limit; else `backlog=(fill-0.5)/0.5`, `crowded = 0.05*backlog/max(1e-6,1-backlog)`, `paced = 0.05*backlog*max(0, download_rate/(write_rate*0.9) -1)` (write rate from WriteMonitor), delay = `min(0.5, max(crowded, paced))`.
- Pause: `pause()` (D:441): sets `paused`; `BPSMeter.reset()` and forget write rate if no forced jobs; `autodisconnect` (default True) -> `disconnect()`; `preserve_paused_state` persists. `resume()` clears. `no_active_jobs()` = paused and no forced jobs; with it, idle connections get no new work and prepared-but-unsent requests are returned. `paused_for_postproc` (pause_on_post_processing): holds new requests. `pause_all/unpause_all` (global flag + pause/resume).
- Pause for duration: `Scheduler.plan_resume(minutes)` (scheduler.py:381): if >0 set `pause_end = now+minutes*60`, schedule one-shot resume at that time (ignored if superseded), and `Downloader.pause()`; if 0 -> clear and `unpause_all`. API `pause` calls `plan_resume(0)` then `pause()`; `resume` calls `plan_resume(0)` then `unpause_all`. `pause_int()` = remaining `"m:ss"` (negative sign if overdue); `pause_check` force-resumes on negative timer.
- Quota: BPSMeter (section 8.4) pauses on `left <= 0`; `check_server_quota` (D:1115, run every 10 min by scheduler): per server with `quota` set, if `quota + usage_at_start < grand_total[server]` -> notify, clear that server's quota setting (it is only a warning/notification). `check_server_expiration` (D:1096): warn when `expire_date` is within 5 days (`<6`), clear on/after the day.
- Disk-full/disk-error pauses downloader (ASM:357-369, DEC:130-141); free-space check after each file completes (ASM:403-447: required = `download_free` (default 500M) + nzf.bytes in download dir; complete dir checks when direct-unpack or past 90% of non-par2 bytes) -> `Downloader.pause()` (+ autoresume plan when `fulldisk_autoresume`).

### 4.6 Timeouts
- Connection `timeout = now + server.timeout` set at init_connect, on each article queued, after finish_connect and after every successful read (N:124,234,368,173). `nw.timeout` also used as post-reset backoff (4.3). Busy connection past timeout -> reset with bad_connection.
- Idle-time unsolicited data (`decoder.expected == 0` and bytes arrive) -> `ConnectionError("Unsolicited data from server")` -> reset (N:352-354). Read of 0 bytes -> `ConnectionError("Server closed connection")`.
- `socket.setdefaulttimeout(60)` (`DEF_NETWORKING_TIMEOUT`).

### 4.7 Statistics
- Per job: `update_download_stats(bps, server_id, bytes_received)` when a full article (220/222) is received: `avg_bps_total += bps/1024; avg_bps_freq += 1` (if bps) and `servercount[server_id] += bytes_read` (N:251-255). `download_time = int(bytes_downloaded / (avg_bps_total/avg_bps_freq*1024))` in `set_download_report`.
- Per server: BPSMeter (section 8).

---------------------------------------------------------------------------
## 5. NNTP protocol details

### 5.1 Greeting / auth (N:115-173)
- On connect a response is expected with no request (`decoder.expect(None)`): the server greeting. `finish_connect(code, message)` is driven by each response before `ready`:
  - If no username, no password and not `force_login`: mark ready immediately (user/pass flags true) — greeting 200/201 means ready.
  - 480 ("authentication required") at any time: reset login flags, `force_login=True`, not ready.
  - code in (400, 500, 502) -> `NNTPPermanentError` (see 4.4).
  - Not yet user_sent: queue `authinfo user <username>\r\n` (note lowercase, `%s` of username even if None -> "None"), set user_sent.
  - elif not user_ok: 381 -> user_ok; 281 -> user_ok, pass_sent, pass_ok, ready.
  - user_ok and not pass_sent: queue `authinfo pass <password>\r\n`; pass_sent.
  - elif user_ok and not pass_ok: code != 281 -> NNTPPermanentError (e.g. 481, 482, 502); else ready=True.
  - Timeout reset to `now + timeout` after each step.
- Auth commands go through the same single-slot `next_request` queue; no pipelining until `ready` (N:418).
- No `MODE READER`, `CAPABILITIES`, or `GROUP` is sent (field `group` unused). Articles are fetched by message-id only.
- On close: `QUIT\r\n` sent (best effort, then 10 ms sleep) only if the connection was `ready` (N:769-782).

### 5.2 Commands (N:232-244)
- Download: `BODY <message-id>\r\n` when `server.have_body` else `ARTICLE <message-id>\r\n`. Message-id is the NZB segment text verbatim wrapped in `<>`.
- Precheck: `STAT <id>\r\n` if `have_stat` else `HEAD <id>\r\n`.
- If the server replies `500` to the command: precheck -> `have_stat=False` else `have_body=False`; the article is discarded back to the queue without counting a try (so it is retried with the fallback command) (N:282-291).

### 5.3 Response code handling for article requests (N:246-324)
- 220 (ARTICLE) / 222 (BODY): success path -> stats update, `bad_cons=0`, errormsg/warning cleared, `Downloader.decode(article, response)`.
- 223 (STAT) or 221 (HEAD fallback in precheck): "article present" (treated as article_done).
- 411, 423, 430, 451: article missing on this server -> same completion path with no payload -> `decode()` -> `search_new_server` (move to next server) or mark missing. (430 no such article; 423 no article with that number; 411 no such group; 451 removed/dmca.) Counted as tried and failed on that server.
- 281/381/480/481/482 or any response while not ready or without article: routed to `finish_connect_nw` (login flow).
- Anything else (e.g. 400, 502, 503, unknown): warn unless in (400, 502, 503); reset connection (`wait=False`, `bad_connection=True`, `count_article_try=False`, article handed back with default retry) — note `article=article` passed so it is discarded back (not counted).
- Pipelining: `decoder.expected` = number of in-flight requests; a new request is only written if `expected < server.pipelining_requests` (default 2) (N:466); otherwise the socket is switched to READ only to avoid hot looping. Requests are matched to responses in FIFO order via the decoder's pending queue (each carries its Article as `context`). Before writing, if the job was removed or is Paused (and not FORCE) the request is discarded back (N:470-475). Partial sends are buffered in `nntp.write_buffer` and flushed on next WRITE event. A request is only queued if the server is active, not restarting, and downloader not paused/shutdown/disconnecting (N:418-441).
- `NNTP_BUFFER_SIZE` = 256 KiB receive buffer per connection; `NTTP_MAX_BUFFER_SIZE` = 10 MiB: a line that cannot be processed in a full buffer raises BufferError -> reset ("Decoder buffer full"); an oversized article keeps nothing and is fetched elsewhere (D:800-805).

### 5.4 Framing (handled in sabctools; implement per RFC 3977 + SAB rules)
- Responses: status line `NNN text\r\n`. For 220/222 (and 221 HEAD) a multi-line data block follows, terminated by a line containing only `.` (`\r\n.\r\n`); lines starting `..` are dot-unstuffed to `.`. Single-line responses (223, 4xx, 5xx, 2xx auth) have no body. Decoder yields `status_code`, `message`, `bytes_read` (raw bytes consumed for the response incl. status line, used for server byte accounting, N:255), and for 220/222 decoded payload attributes (section 6).
- Since the body can contain UU (lines beginning `begin `/ 'M...' 61-char lines) instead of yEnc, the decoder reports `format` (`EncodingFormat.UU` vs yEnc).

---------------------------------------------------------------------------
## 6. Decoding (decoder.py + sabctools contract)

### 6.1 What the engine requires from the codec (DEC:198-258)
Decoder response attributes used: `status_code, message, bytes_read, data` (bytearray or None when streamed), `bytes_decoded`, `part_begin` (0-based byte offset of this part in file), `part_size` (bytes in `=ypart` range, end-begin+1... as reported), `file_name`, `file_size` (`=ybegin size`), `crc` (CRC32 of decoded part if body CRC was valid else None), `end_size` (size claimed by `=yend`), `block_size`, `block_crcs` (array of CRC32s per par2 block-size slice, only when a par2 block size was passed to `expect`), `lines` (raw lines for failure inspection), `format`, `baddata` (uu), `sink_failed`/`sink_error`.
- Request-time inputs to `decoder.expect(article, sink, block_size, max_end)`: `block_size = nzo.par2_block_size(filename)` (0 if unknown), `max_end = nzf.file_size` (a part whose range ends beyond it is discarded), optional `sink` FileWriter for streaming.

### 6.2 yEnc rules to implement (standard yEnc 1.3/1.4 as consumed by SAB)
- Header lines: `=ybegin part=N total=T line=L size=S name=NAME` (name is the rest of line, may contain spaces; single-part posts have no `part`), `=ypart begin=B end=E` (1-based inclusive; `part_begin = B-1`, `part_size = E-B+1`), trailer `=yend size=Z [part=N] [pcrc32=XXXXXXXX] [crc32=XXXXXXXX]`. Multi-part: expected CRC = `pcrc32`; single part: `crc32`. Keys case-insensitive; crc hex, accept `crc32` as fallback for single-part.
- Data lines: each byte `b`: if `b == '='` take next byte `c` and emit `(c - 64 - 42) & 0xFF`; else emit `(b - 42) & 0xFF`. CR and LF are ignored (never data); line length irrelevant. Escape at end of line may continue on next line in lenient decoders (sabctools tolerates). Leading `..` dot-unstuffing is done before decoding.
- Decoded size `bytes_decoded` must equal `=yend size` (`end_size`); if they differ the CRC is invalidated (`crc=None`, DEC:247-250) => treated as bad data. If CRC missing/mismatch -> `BadData` with the decoded bytes still available.
- Partial/odd cases the engine copes with: no `=ypart` (single part: begin=0, size=bytes); no `=ybegin` -> `BadYenc`/ValueError (not decodable); header-less article body; decoded 0 bytes.

### 6.3 Post-decode flow (DEC:74-195)
`decode(article, response)`:
- precheck: always goes down the "BadYenc" branch (no decoding); for 223 (STAT) -> success. Otherwise inspect header lines: any line starting `message-id:` (lowercase compare) -> success (after stripping `<id>` content so the id text itself cannot match keywords); any non-`x-` line containing `dmca`, `removed`, `cancel` or `blocked` -> failure (article removed) regardless.
- Non-precheck: UU -> `decode_uu` else `decode_yenc`; success -> `article_success=True`.
- Exceptions:
  - `MemoryError`: warn, `Downloader.pause()`, `article.allow_new_fetcher()`, return (retry later).
  - `BadData(data)` (CRC mismatch or bytes mismatch): `search_new_server`; if another server exists -> return (re-fetch there); else keep `error.data`, count `bad_articles` (inside `search_new_server` helper, DEC:291-298), and STORE the data anyway (so par2 can repair), `article_success=False` (so registered as failed).
  - `BadUu`: try next server; else bad_articles.
  - `SinkFailed`: refetch (search_new_server).
  - `OSError`: disk full -> error "Disk full! Forcing Pause" else "Disk error on creating file"; pause downloader; `allow_new_fetcher`; return.
  - `BadYenc`/`ValueError` (malformed): body-line scan as in precheck: if a `message-id:` header line appears the article counts as success (a text/NZB-less article with headers — e.g. a non-yEnc posting); a DMCA/removed/cancel/blocked keyword flips to failure; no message-id -> failure "Badly formed yEnc". On failure try next server else bad_articles.
  - Any other exception: warn, next server else bad_articles.
- After handling: if `decoded_data` (bytearray): `ArticleCache.save_article(article, data)`; `article.decoded=True`; elif success and not precheck (streamed): `article.on_disk=True`. Then `NzbQueue.register_article(article, article_success)`.
- `decode_yenc` side effects: sets `data_begin, data_size, decoded_size, block_size, block_crcs`, `nzf.type="yenc"`; if data in memory and not `filename_checked` and a filename was in the header: `md5of16k = md5(data[:16384])` when first article, then `verify_nzf_filename(nzf, file_name)`; `article.crc32 = crc` (None on mismatch -> raises BadData after setting); if `nzf.file_size is None and data_size`: `file_size = par2_file_size(filename) or response.file_size` (under file_lock). 
- `decode_uu`: no bytes -> BadUu; `baddata` -> BadData; sets `decoded_size`, `block_size/block_crcs=None`, `nzf.type="uu"`; filename/md5of16k as above; `crc32 = response.crc`. UU files are never direct-written (no offsets) and are appended sequentially.
- Article is "failed" in DB terms when `register_article(success=False)`: `article.failed=True` and its bytes remain in `bytes_left`.

---------------------------------------------------------------------------
## 7. Assembler and article cache

### 7.1 Article cache (articlecache.py)
- Limit: `cache_limit` setting (string with units; default derived by `get_cache_limit` M:835: 1/4 of RAM, capped at `DEF_ARTICLE_CACHE_MAX` 1G, min 32M valid; Windows/macOS fallback `DEF_ARTICLE_CACHE_DEFAULT` 500M; Linux fallback empty = no memory cache). Upper bound: 4 GiB on 64-bit/macOS/Windows (1 GiB else), further capped to `memory - 512 MiB` (`ARTICLE_CACHE_RESERVED_MEMORY`). `limit < 0` -> use the upper limit; else `min(limit, upper)`. `non_contiguous_trigger = int(limit * 0.5)` (AC:128-137).
- `save_article` (AC:159-187): add to `nzo.saved_articles` (skip entirely if job `pp_or_finished`); `Assembler.add_ready_bytes(article)` (decoded_size tracked per nzf); if the article is `lowest_partnum` and the file is neither `import_finished` nor `filename_checked` -> immediately write to disk (cache file or direct write) so first articles never pile up; elif `cache_limit` and `reserve_space(len)` (`cache_size + len <= limit`) -> keep in memory table; else flush to disk.
- Flush to disk (`__flush_article_to_disk` AC:236-248): if `direct_write` and `Assembler.assemble_article(article, data)` succeeds (file offset known & file size known & range inside file & filepath prepared) -> written directly to final file at its offset, remove from `saved_articles`; else fallback: save raw bytes to `<admin>/<art_id>` (`get_art_id` = `get_new_id("article", admin_path)`).
- `load_article` pops from memory (freeing reserved space) or loads and deletes the art file (`remove=True`); removes from `saved_articles`.
- Background thread: waits (<=5 s) for `should_flush()` = `direct_write and cache_limit and (cache_size > non_contiguous_trigger or (cache_size and downloader no_active_jobs))`; then `flush_cache` forces non-contiguous assemble (`allow_non_contiguous=True`) once per nzf that has an article that `can_direct_write`; sleeps 0.5 s between runs.
- `purge_articles(set)` for job deletion; `flush_articles` on shutdown (write everything to art files).
- `Article.can_direct_write` (A:213): `data_size` truthy and `nzf.type == "yenc"` and `nzf.file_size` known and `data_begin + data_size <= file_size` and `nzf.prepare_filepath()` returns a path.

### 7.2 Assembler thread (assembler.py)
- Config: `direct_write` default True (write each part at its yEnc offset into a pre-sized sparse file), `direct_decode` default True (decoder streams straight into the file, N:175-218). `assembler_trigger = max(1, int(cache_limit * 0.05))` (`ASSEMBLER_TRIGGER_PERCENTAGE`).
- Task queue entries `(nzo, nzf, file_done, allow_non_contiguous, direct_write)`; `process(nzo)` with no nzf = job finished -> remove from queue (`cleanup=False`), clear ready bytes, `PostProcessor.process`.
- `process(nzo, nzf, file_done, allow_non_contiguous, article)` -> `should_queue_nzf` (ASM:258-296):
  1. `file_done` -> always queue.
  2. already queued (`queued_nzf`) -> no.
  3. first article arrived, filename checked, `import_finished` False -> queue ("always write").
  4. `next_ready` = next unwritten article (`decodetable[assembler_next_index]`) is decoded, on_disk or failed; if `next_ready` and now > `queued_next_time[nzf]` (every `ASSEMBLER_WRITE_INTERVAL`=5 s) -> queue.
  5. Not direct-write or not yenc (append mode): queue iff `next_ready and ready_bytes >= trigger and nzf.has_contiguous_ready_bytes(trigger)`.
  6. Direct write: `allow_non_contiguous` -> queue; else `next_ready and ready_bytes >= trigger`.
- `assemble(nzo, nzf, file_done, allow_non_contiguous, direct_write)` (ASM:450-549): iterate `decodetable` from `assembler_next_index`:
  - stop if job Deleted; if `allow_non_contiguous and not article.tries and not paused`: break (articles not yet requested).
  - `on_disk or failed`: advance `assembler_next_index` while no gaps seen (`skipped` False) and add decoded_size to running offset if a writer is open and the article was on disk.
  - not `decoded`: if `file_done` -> skip (missing piece); elif `allow_non_contiguous` -> `skipped=True`, continue; else break.
  - `data = load_article`; empty -> mark `failed`, crc32=None, continue.
  - If `data_size and file_size and data_begin + data_size > file_size` -> article marked failed (crc None), not written (leave to par2).
  - Open writer (first time): `Assembler.open` -> `offset = nzf.contiguous_offset()`; if direct_write, `preallocate` (file_size known; `writer.preallocate(file_size)` sparse; `SparseUnsupported` -> set `cfg.direct_write=False` globally and fall back).
  - Write: if direct_write and `article.can_direct_write` -> `writer.write(data, article.data_begin)`; else (append mode): offset moves forward only: `offset = max(offset, data_begin)` when begin >= offset, write at running offset, and if `pos != data_begin` set `nzf.direct_written=False` (affects `blocks_destroyed`); abort if direct_write requested but a gap was skipped and not final.
  - After write: `article.on_disk=True`, `remove_ready_bytes`, advance `assembler_next_index` if sequential.
  - At end with `file_done`: if `direct_write` and file_size known and not preallocated, preallocate (so truncated/missing trailing parts still produce full-size file); `nzf.assembled=True`.
- On `file_done` (ASM:373-388), after assembly: `clear_ready_bytes(nzf)` (also closes the writer), `nzf.remove_admin()` (delete article DB file), then: rar file (`rarfile.is_rarfile`) -> `check_encrypted_and_unwanted` + `nzo.add_to_direct_unpacker(nzf)` (**direct-unpack trigger**; DirectUnpacker is created on first rar and receives each completed rar volume; abort if too many bad articles >5, pp unpack disabled, cat/name change); elif par2 signature -> `nzo.handle_par2`.
- Per-file free-space check before assembling a finished file when not paused (ASM:403-447, 4.5).
- Writers: handles cached per nzf; at most `ASSEMBLER_MAX_IDLE_WRITERS`=32 idle, streaming limited to `ASSEMBLER_MAX_STREAM_WRITERS`=512 concurrent handles (above that decode to memory).
- Streaming decode condition (`article_sink`, N:175-218): requires `direct_decode` and `direct_write`, `WriteMonitor.allow_direct_decode`, `nzf.type == "yenc"` (known only after first article decoded), article is NOT `lowest_partnum`, `prepare_filepath()` succeeds, a writer is available and the file can be preallocated. Otherwise decode to memory and cache.
- Encrypted/cloaked RAR checks (ASM:569-821): `pause_on_pwrar` default 1; `is_cloaked`: a member `.rar` whose base is a prefix of the outer name with <8 extra chars, <3 members, not subtitle-like; or "password" in member name (non-video ext). Passwords tried: `correct_password`, user password, meta passwords, `nzo_info["password"]`, password file lines (stripped, max-30 warning). Result: `encrypted=-1`+correct_password when one works, 1 when none (pause or abort per setting). Unwanted extensions inside RAR (`action_on_unwanted_extensions`: 1 pause once (unwanted_ext=1), 2 abort via `end_job` with fail_msg "Aborted, unwanted extension detected").

### 7.3 CRC / md5 tracking
- Per article: `crc32` (of decoded part), `decoded_size`, `data_begin`, `data_size`, `block_size`, `block_crcs` (per-par2-block CRCs, sabctools computed). `NzbFile.finalize_crc32` (F:256): combine article CRCs in `decodetable` order with `crc32_combine(crc, article_crc, decoded_size)`; None if any article lacks crc/decoded_size. md5: only `md5of16k` (first 16384 decoded bytes of first article) per file, and job-level `md5sum` of article ids (1.4). Whole-file md5/par2 verification is post-processing.

---------------------------------------------------------------------------
## 8. BPS meter (bpsmeter.py)

### 8.1 Speed
- `update(server, amount)`: just accumulates into `cached_amount[server]` and `sum_cached_amount` under a lock (called per read).
- `update()` (no args; called by downloader loop every 0.05 s and elsewhere) (BPS:277-372): flushes cached amounts into `day/week/month/grand_total[server]` and `timeline_total[server][day_label]`. Smoothing, for each server: `server_bps = (server_bps*dt_last + cached)/dt_total`; overall: `bps = (bps*dt_last + total_cached)/dt_total`, where `dt_total = max(t - start_time, 1e-6)`, `dt_last = max(last_update - start_time, 1e-6)`. Then `last_update = t`; the window start slides: if `start_time < t-5`, `start_time = t-5` (so a ~5 second moving window). If `bps < 0.01` -> `reset()` (zero bps, start/log/last_update = now). Debug-log every 5 s.
- History for graph: every >1 s `bps_list.append(int(bps/1024))` (KiB/s) in a deque of `BPS_LIST_MAX=275` zeros-initialised; `add_empty_time` appends zeros for skipped seconds (up to 275). `get_bps_list` returns every `refresh_rate`-th sample.
- `reset()` also called when downloader paused/idle.

### 8.2 Periods
- Boundaries (local time): `end_of_day` = next midnight; `end_of_week` = next Monday 00:00; `end_of_month` = 1st of next month 00:00. When `t > end_of_day`: new `day_label` (`%Y-%m-%d`), `end_of_day = tomorrow(t) - 1.0`, `day_total={}`, delayed_assembler counter reset; if `t > end_of_week`: `week_total = {}`, `end_of_week = next_week(t)-1`; if `t > end_of_month`: `month_total={}`, `end_of_month = next_month(t)-1`; then `init_server_stats` for every server.
- `init_server_stats(server)`: ensure keys in cached_amount, server_bps, day/week/month/grand_total (0), `timeline_total[server][day_label]=0`, `article_stats_tried/failed[server][day_label]=0`.
- `get_sums()` -> (grand, month, week, day) sums over servers; `amounts(server)` -> (grand, month, week, day, timeline dict {date: bytes}, tried dict, failed dict).
- Article stats: `register_server_article_tried(server)` per fetched article (D:568), `register_server_article_failed(server)` per `search_new_server` (A:198), both `+= 1` on today's label.
- Persisted (`BYTES_FILE_NAME`): tuple (last_update, grand_total, day_total, week_total, month_total, end_of_day, end_of_week, end_of_month, quota, left, q_time, timeline_total, article_stats_tried, article_stats_failed); stats columns 12-13 optional on load. Fallback `defaults()` seeds fake server "x" from history DB sizes. `clear_server` deletes a server's counters and saves.

### 8.3 `delayed_assembler` counter: incremented (at most once per second) when the assembler delay >= 0.2 s.

### 8.4 Quota
- Config: `quota_size` (string, bytes with units, empty = none), `quota_day` ("<day#> <hh:mm>", either optional; regexes `^\s*(\d+)[^:]*` and `(\d+):(\d+)\s*$`), `quota_period` d/w/m (default m), `quota_resume` (default False).
- `update()` subtracts the flushed total from `left` when `have_quota and quota_enabled`; then `check_quota()` (outside the lock): `left <= 0` -> `Downloader.pause()` + warning; notifications at >=75%, >=90%, >=100% used (highest not yet notified, tracked in `quota_notifications_sent`).
- `reset_quota(force)`: when `have_quota and now > q_time - 50` (or force) -> `quota = left = quota_size`, notifications reset, optional auto-resume (`quota_resume`), `next_reset()`. Returns False after reset else True (still paused).
- `next_reset`: daily: today at q_hour:q_minute unless already passed (>= current minute) then tomorrow; weekly (`q_day` 1..7 = Mon..Sun): next occurrence of that weekday/time (today only if time not passed); monthly (`q_day` 1..31 clamped to the last day of the month; leap-year simple %4 rule): this month's date unless passed, else next month.
- `change_quota`: when never set, uses last period's usage as `left`; on quota change `left = new - (old_quota - left)`; resume if `left > 0.5` and allowed. Scheduler actions `enable_quota/disable_quota` toggle `quota_enabled` (disable also resumes).

---------------------------------------------------------------------------
## 9. Reimplementation checklist of non-obvious invariants
1. Segment md5 includes skipped segments; article id compared as raw element text.
2. Partnum dedup: first wins; different id counts as `duplicate_articles` bad article; sizes outside (0, 8 MiB) rejected and counted as `bad_articles`.
3. Files sorted by key (1.5/2.5), but first-article fetch order is NZB order.
4. Queue insertion at END of equal-priority group; `switch` mutates priority; sort re-groups by priority.
5. An article needs all lower-numbered-priority active servers tried first; failure on server moves to next server with `priority >= fetcher.priority`; try-lists propagate to nzf/nzo and are reset on `allow_new_fetcher`.
6. 411/423/430/451 = article missing (not an error); 500 on BODY/STAT = capability fallback; other codes reset the connection.
7. CRC/size mismatch: try other servers first; if none left, keep bad data anyway for par2 but count as failed article.
8. Hopeless check: `>5` bad articles AND ratio `< 100.2%` of non-par2 bytes; plus 80%-of-first-articles check (>=10 files) and par2 block-capacity check (`blocks_beyond_recovery`).
9. Par2 vol files postponed into extrapars (when repair on); added back (smallest first) as articles fail, rate-limited at 1/s.
10. Filenames: par2 16k hash first, then yEnc name (only if not obfuscated and the NZB name has no `.par2`), file path fixed only after the first article processed; unique-suffix `.N` before extension.
11. Direct write: parts written at `data_begin` into a preallocated sparse file whose size comes from par2 (preferred) or yEnc `size`; parts that exceed file size are dropped (marked failed).
12. Cache flush: first articles always to disk; memory otherwise until limit; background flush above 50% limit; assembler triggers at 5% of cache per file or every 5 s.
13. Speed: ~5 s moving-window BPS; limit enforcement sleeps 10 ms while above limit; assembler backpressure up to 0.5 s per 0.05 s tick.
14. Pause = no new requests (in-flight finish); FORCE-priority jobs still download while paused; quota exhaustion pauses.

---------------------------------------------------------------------------
## 10. Test references (behavioural fixtures worth porting)
- `tests/test_nzbparser.py:33` parses an NZB made from `tests/data` files, checks filenames, sizes, meta `category`/`password` lists; bad-input tests (duplicate parts, strange sizes, dates) are TODO/xfail (:70).
- `tests/test_nzbfile.py:72` sort consistency fixtures (par2/rar/vol ordering sets, two-episode set); `:94`/`:116` article table release/locks.
- `tests/test_nzbarticle.py:39-140` get_article server-priority rules and try-list sharing.
- `tests/test_misc.py:1194+` subject filename extraction fixtures (e.g. `'Great stuff (001/143) - "Filename.txt" yEnc (1/1)'` -> `Filename.txt`; `""x"" yEnc` -> x; unquoted `Re: REQ ... .epub (1/1)` -> the epub name; quoted name may have over-long extension).
- `tests/test_downloader.py:182-330` login flow, hard reset, one read per select event, unsolicited response resets, failed send retried, pipelining limit.
- `tests/test_nzbqueue.py`, `test_assembler.py`, `test_decoder.py`, `test_par2file.py`, `test_deobfuscate_filenames.py`, `test_bpsmeter.py` (small) cover the corresponding sections.

## 11. Constants quick table
MAX_BAD_ARTICLES 5 (C:94) | max article size 2^23 (P:466) | ASSEMBLER_TRIGGER_PERCENTAGE 0.05 | ASSEMBLER_DELAY_FILL 0.5 | ASSEMBLER_MAX_DELAY 0.5 | ASSEMBLER_DRAIN_MARGIN 0.9 | ASSEMBLER_WRITE_INTERVAL 5.0 | ASSEMBLER_MAX_IDLE_WRITERS 32 | ASSEMBLER_MAX_STREAM_WRITERS 512 | DOWNLOADER_TICK 0.05 | NNTP_BUFFER_SIZE 256 KiB | NTTP_MAX_BUFFER_SIZE 10 MiB | DEF_PIPELINING_REQUESTS 2 | PROSPECTIVE_ADD_INTERVAL 1.0 | ARTICLE_CACHE_RESERVED_MEMORY 512 MiB | _ARTICLE_PREFETCH 20 | _SERVER_CHECK_DELAY 0.5 | BPS_LIST_MAX 275 | penalties (min): 3/5/10/10/10/10/1/0.1 | DEF_NETWORKING_TIMEOUT 60 | DEF_FOLDER_MAX 246 | DEF_FILE_MAX 245 | SCAN_LIMIT (par2) 10 MiB.

## 12. Config defaults referenced (cfg.py)
bandwidth_perc 100 (:402), bandwidth_max "" (:434), cache_limit "" (:435), download_free 500M (:459), max_art_tries 3 min 2 (:483), top_only False (:484), pre_check False (:489), fail_hopeless_jobs True (:493), fast_fail True (:494), auto_disconnect True (:495), no_dupes 0 (:498), no_smart_dupes 0 (:500), dupes_propercheck True (:501), pause_on_pwrar 1 (:502), direct_unpack False (:506), propagation_delay 0 min (:507), replace_* False (:509-511), enable_all_par False (:514), enable_par_cleanup True (:560), unwanted_extensions [] / action 0 (:517-518), quota_period m (:528), quota_resume False (:527), start_paused False (:558), preserve_paused_state False (:559), allow_incomplete_nzb False (:578), no_penalties False (:583), allow_old_ssl_tls False (:585), direct_write True (:588), direct_decode True (:589), req_completion_rate 100.2 [100,200] (:597), size_limit "0" (:601), max_foldername_length 246 (:605), ipv6_servers True (:607), downloader_sleep_time 10 (:613), receive_threads 2 (:614), server defaults config.py:572-594 (port 119, timeout 60 [20..240], connections 1, ssl_verify 3, priority 0 [0..99], pipelining 2 [1..20], retention 0), default category `*`: pp 3, script None, priority NORMAL (config.py:1184).
