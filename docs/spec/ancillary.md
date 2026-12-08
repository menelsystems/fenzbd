# SABnzbd ancillary subsystems: behavioural spec

Source root: `sabnzbd/` (paths below relative to it; `SABnzbd.py` is the entry script). Line numbers refer to the reference copy. This is a Starlette/uvicorn-era SABnzbd (CONFIG_VERSION 19, sessions.sab, history DB user_version 9).

---
## 1. History database (`database.py`)

### 1.1 File & connection
- File: `<admin_dir>/history1.db` (`constants.py:58-59` DB_HISTORY_NAME = "history%s.db" % 1). admin_dir default `admin` rooted at DIR_LCLDATA (`cfg.py:472`, constants.py:66).
- Created only if file missing at first connect of process (`database.py:74`). SQLite, `isolation_level=None` (autocommit), `row_factory=sqlite3.Row` (:82-85).
- PRAGMAs (:89-99, failures ignored): `journal_mode=WAL`, `synchronous=NORMAL`, `busy_timeout=5000`, `cache_size=-4000`, `temp_store=MEMORY`, `mmap_size=16777216`.
- At first startup: `VACUUM`, read `PRAGMA user_version`, apply migrations (:105-202).
- Pool (`HistoryDBPool`, :632): max 5 connections, LIFO, checkout timeout 10 s then temporary overflow connection. Rust: any pool is fine; just ensure one writer at a time.
- Error handling (`execute`, :204-255): "is locked" -> sleep 0.5s, retry once. "readonly" -> log error, report success. Errors matching `not a database|malformed|no such table|duplicate column name` -> log "Damaged History database, created empty replacement", delete file, recreate. Other errors -> log, rollback, return False.
- Backup: online backup API snapshot (`history_db_snapshot`, :908). History DB and `totals10.sab` are in CONFIG_BACKUP_FILES (constants.py:96).

### 1.2 Schema (created fresh at `create_history_db`, :257-297; user_version = 9)
```sql
CREATE TABLE history (
 "id" INTEGER PRIMARY KEY,
 "completed" INTEGER NOT NULL,      -- unix seconds
 "name" TEXT NOT NULL,              -- nzo.final_name
 "nzb_name" TEXT NOT NULL,          -- nzo.filename
 "category" TEXT, "pp" TEXT,        -- pp: "" | "R" | "U" | "D"  (PP_LOOKUP, unknown "X")
 "script" TEXT, "report" TEXT,      -- report: "future" for failed URL fetch else ""
 "url" TEXT, "status" TEXT, "nzo_id" TEXT,
 "storage" TEXT,                    -- final completed path (clip_path'd)
 "path" TEXT,                       -- incomplete download path
 "script_log" BLOB,                 -- zlib-compressed utf8 script output
 "script_line" TEXT,
 "download_time" INTEGER, "postproc_time" INTEGER,
 "stage_log" TEXT,                  -- see 1.5
 "downloaded" INTEGER, "completeness" INTEGER,  -- completeness unused
 "fail_message" TEXT, "url_info" TEXT,
 "bytes" INTEGER, "meta" TEXT,      -- meta unused
 "series" TEXT,                     -- unused (kept for downgrade)
 "md5sum" TEXT, "password" TEXT, "duplicate_key" TEXT,
 "archive" INTEGER,                 -- NULL = visible, 1 = archived
 "time_added" INTEGER);
CREATE UNIQUE INDEX idx_history_nzo_id ON history(nzo_id);
CREATE INDEX idx_history_archive_completed ON history(archive, completed DESC);
CREATE TABLE rss (   -- RSS state lives in the same DB file, see section 2.6
 "id" INTEGER PRIMARY KEY, "feed" TEXT NOT NULL, "state" TEXT NOT NULL, "title" TEXT NOT NULL,
 "url" TEXT NOT NULL, "infourl" TEXT, "category" TEXT, "cat" TEXT, "pp" INTEGER, "script" TEXT,
 "priority" INTEGER, "season" INTEGER, "episode" INTEGER, "size" INTEGER, "rule" INTEGER,
 "age" INTEGER NOT NULL, "initial_scan" INTEGER, "seen_at" INTEGER NOT NULL,
 "downloaded_at" INTEGER, "archived_at" INTEGER, UNIQUE (feed, url));
CREATE INDEX idx_rss_feed ON rss(feed);
CREATE INDEX idx_rss_feed_state ON rss(feed, state);
CREATE INDEX idx_rss_feed_state_downloaded_at_age ON rss(feed, state, downloaded_at DESC, age DESC);
```
Migrations (:122-200): v1 add `series`,`md5sum`; v2 `password`; v3 `duplicate_key` (copy from series); v4 `archive`; v5 `time_added`; v7 dedupe nzo_id (duplicates get random uuid4) + unique index + archive index; v8 create rss table + import legacy `rss_data.sab` pickle; v9 strip `<a href="./scriptlog?name=...">..</a>` from stage_log. (v6 skipped.) A Rust impl can create the v9 schema directly and set `PRAGMA user_version = 9`; existing DBs from SABnzbd should open unchanged.

### 1.3 Insert (`add_history_db`, :432; `build_history_info`, :789)
Columns (25 values): completed=int(now), name=final_name, nzb_name=filename, category=cat, pp=PP_LOOKUP[...], script, report ("future" if futuretype else ""), url, status, nzo_id, storage=clip_path(workdir_complete), path=clip_path(download_path), script_log (zlib.compress of utf8 if non-empty), script_line, download_time=nzo_info.download_time or 0, postproc_time, stage_log, downloaded=bytes_downloaded, fail_message=fail_msg, url_info=nzo_info.details or nzo_info.more_info or "", bytes=bytes_downloaded, duplicate_key, md5sum, password=correct_password, time_added.

### 1.4 History API query (`api.py:615-663`, `database.py:445-505`)
`mode=history` params: `start`, `limit`, `search`, `cat`|`category` (comma list), `status` (comma list), `failed_only` (bool -> statuses=["Failed"], overrides status), `nzo_ids` (comma list), `archive` (int->bool; only `archive=1` shows archived), `last_history_update`.
- If `last_history_update == LAST_HISTORY_UPDATE` (counter, starts 1, bumped by `history_updated()`), response `history: false`.
- `limit` 0/missing -> `cfg.history_limit` (default 10; 0 means unlimited).
- Response `history`: `total_size, month_size, week_size, day_size` (from BPSMeter sums via `to_units`, NOT from the DB), `slots`, `ppslots` (= number of post-processor queue items), `noofslots` (= db total + ppslots), `last_history_update`, `version`.
- SQL: `COUNT(*)` query and select share WHERE `name LIKE ?` + post-clauses:
  - `AND archive = 1` if archive else `AND archive IS NULL`
  - categories: `"Default"` mapped to `"*"`; `AND (category = ? OR category = ? ...)`
  - statuses: `AND (status = ? OR ...)`; nzo_ids: `AND (nzo_id = ? OR ...)`
  - select cols: completed,name,nzb_name,category,pp,script,report,url,status,nzo_id,storage,path,script_line,download_time,postproc_time,stage_log,downloaded,fail_message,url_info,bytes,md5sum,password,duplicate_key,archive,time_added; `ORDER BY completed desc LIMIT start, limit` (limit falsy -> total_items).
- `convert_search` (:768): empty -> `%%`; `*` and space -> `%`; leading `^` -> strip it, append `%` (prefix match); else trailing `$` -> strip, prepend `%` (suffix match); else wrap `%...%`. (SQLite LIKE is case-insensitive for ASCII.)
- Postproc merge (`build_history`, api.py:2128-2198) when not archive: PostProcessor queue items (filtered with same search/cats/statuses/nzo_ids) are prepended; paging: `start > pp_size` -> no pp items, db_start = start-pp_size, db_limit=limit; else pp slice `[start:start+limit]`, db_limit = max(limit-len(slice),0); if db_limit==0 query is still run with limit=1 only to get the total, items dropped. pp items whose nzo_id already in db items are skipped. Total = db_total + pp_size.
- Slot fields (`unpack_history_info`, :850): all selected cols plus `size`=to_units(bytes,"B"), `action_line`="" , `loaded`=false, `archive`=bool, `retry`= (status=="Failed" and path non-empty and exists on disk) or report=="future", `stage_log` parsed to `[{"name","actions":[...]}]` sorted by STAGES order {RSS0,Source1,Download2,Servers3,Repair4,Filejoin5,Unpack6,Deobfuscate7,Script8; unknown 100}.  Active (postproc) slot shape: api.py:2211-2245 (completed=now, storage "", path=clip_path(download_path), status=nzo.status, loaded=nzo.pp_active, retry false, archive false...).

### 1.5 stage_log serialisation
`"%s:::%s" % (stage_name, ";".join(lines))` joined by `"\r\n"` (:810-813). Parse: split `\r\n`, each `split(":::")` must yield exactly 2 parts else skipped; logs split on `;`.

### 1.6 Delete/archive/purge semantics (`api.py:550-612`, `database.py`)
- `mode=history&name=delete&value=<id,id|all|failed|completed>&search&archive&del_files`:
  - archive default TRUE; disabled if `archive=0` or `cfg.disable_archive`.
  - special `all|failed|completed` (value lowercased): failed (also for `all`): if `del_files` remove `path` dirs of failed jobs (`get_failed_paths(search)`: `SELECT path FROM history WHERE name LIKE ? AND status='Failed'`); then archive (`UPDATE history SET archive=1 WHERE archive IS NULL AND name LIKE ? AND status=?`) or delete (`DELETE FROM history WHERE name LIKE ? AND status=?`). completed same with status "Completed". NOTE: only statuses exactly Failed/Completed are touched.
  - explicit ids (comma list): if job is in PostProcessor -> permanent delete via PostProcessor; else if del_files remove incomplete path (only if status Failed), then `UPDATE history SET archive = 1 WHERE nzo_id = ?` or `DELETE FROM history WHERE nzo_id = ?`.
  - empty value -> error "No value". Always `history_updated()` after.
- `mark_as_completed` (`name=mark_as_completed&value=ids`): remove incomplete folder (path of Failed row) then `UPDATE history SET status='Completed' WHERE nzo_id=?`.
- `get_retryable_jobs` (:507): `SELECT nzo_id,path,report FROM history WHERE archive IS NULL AND (status='Failed' OR report='future')`, keep if report=="future" or path exists. Used by `retry_all`.
- Duplicate checks: `have_duplicate_key`: `EXISTS(... WHERE duplicate_key=? AND status != 'Failed')`; `have_name_or_md5sum`: `(name = ? COLLATE NOCASE OR md5sum = ?) AND status != 'Failed'`.
- `get_name`, `get_incomplete_path(nzo_id)` (Failed only), `get_other(nzo_id)` -> (report,url,pp,script,category), `get_script_log` (zlib decompress, "" on failure).
- Auto purge (`auto_history_purge`, :384) driven by `history_retention_option` (default "all") and `history_retention_number` (min 1): 
  - `all` no-op. `number-archive`: `UPDATE history SET archive=1 WHERE status='Completed' AND archive IS NULL AND id NOT IN (SELECT id FROM history WHERE status='Completed' AND archive IS NULL ORDER BY completed DESC LIMIT n)`. `number-delete`: `DELETE ... WHERE status='Completed' AND id NOT IN (SELECT id ... WHERE status='Completed' ORDER BY completed DESC LIMIT n)`. `days-archive`: archive Completed w/ `completed < now - n*86400` and archive IS NULL. `days-delete`: delete those (no archive IS NULL clause). `all-archive`/`all-delete`: archive_with_status / remove_with_status(Completed, search "" i.e. `%%`). Failed jobs are never purged.
  - Runs daily 00:00 via scheduler `midnight_history_purge` and once at startup in `delayed_startup_actions` (`__init__.py:~540`).

### 1.7 Stats (day/week/month/total)
- API `*_size` values come from BPSMeter (`bpsmeter.py:402 get_sums`: sum of grand/month/week/day dicts, persisted in `admin/totals10.sab`, day resets at local midnight, week on Monday, month on the 1st; `this_week`: walk back to Monday 00:00 local, `this_month`: 1st 00:00 local, bpsmeter.py:53-73).
- `HistoryDB.get_history_size` (:552): `SUM(bytes)` total, `WHERE completed > this_month(now)`, `WHERE completed > this_week(now)`; returns NULL (None) when empty. Used by status/other callers, not by `mode=history`.
- `to_units` (misc.py:631): <1024 plain int (no unit unless postfix); K/M/G/T/P with one decimal from M up, e.g. `"1.5 G"` or with postfix `"1.5 GB"`; `from_units` (:606) parses `\d+\.*\d*\s*[KMGTP]?` x1024^n, `-1` special.

---
## 2. RSS (`rss.py`)

### 2.1 Config (`config.py:732`, `cfg.py:551,571,595,635`)
Section `[rss]` with sub-section per feed name: `uri` (list, >=1 required, stripped), `cat`, `pp`, `script`, `enable` (bool), `priority` (default -100, range -100..2), `fetch_duplicates` (bool), plus `filter0..filterN` each a 7-item list `[cat, pp, script, type, value, priority, enabled]`. New feed's default filter set: `["","","","A","*",-100,"1"]`. Globals: `rss_rate` (minutes, default 60, min 15, max 1440), `rss_filenames` (bool, default false), `rss_odd_titles` (default `nzbindex.nl/, nzbindex.com/, nzbclub.com/`), `email_rss`. Feed names stripped of ` []`.
Special sites (`special_rss_site`): URL matches (case-insens substring) any of rss_odd_titles or rss_filenames on -> nzbname not set from title (`nzbname=None`, job named from NZB filename).

### 2.2 Fetch/parse (`fetch_rss` :1090, `from_feed_entry` :186)
- URIs: `" "->"%20"`, `feed://` -> `http://`; fetched with `feedparser.parse(uri)` (User-Agent `SABnzbd/<version>`, HTML sanitising off, relative URIs not resolved). Custom namespaces `http://www.newznab.com/DTD/2010/feeds/attributes/` registered as newznab; `<newznab:attr name= value=>` (also nZEDb/nzedb/nntmux attr tags) stored into `entry.newznab[name]=value`; `usenetdate` additionally parsed to `usenetdate_parsed`.
- Entry link: if enclosures present -> first enclosure whose `type` absent or `application/x-nzb`: `href` as link, `int(length)` as size (any exception -> pass); else `entry.link` or `entry.links[0].href`. `infourl` = `entry.id` if it differs from link and starts with http (case-insens).
- Size fallback (if size==0): from description (`\n`/`&nbsp;` -> space) regex `Size:\s*(\d+\.\d+\s*[KMG]?)B\W*` else `\W*(\d+\.\d+\s*[KMG]?)B\W*` (case-insens), via `from_units`.
- Age: `newznab.usenetdate_parsed` (UTC) else `published_parsed` (UTC) else None.
- Season/episode: first digit-run of `newznab.season`/`newznab.episode` else 0.
- Category (indexer category): `entry.cattext`, else `entry.category`, else `entry.tags[0].term` (nzb.su), else description up to first `<br>`/`<br/>`, HTML tags stripped, trimmed, else "".
- link: strip, spaces -> `%20`; skip entry if empty or not starting with "http" (case-insens).
- Feed-level errors (appended to error list, helpful_warning logged): status 401/402/403 "Do not have valid authentication for feed %s"; 5xx "Server side error (server code %s); could not get %s on %s"; no entries + `feed.error` "Failed to retrieve RSS from %s: %s"; bozo with no entries: CERTIFICATE_VERIFY_FAILED -> "Server %s uses an untrusted HTTPS certificate - https://sabnzbd.org/certificate-errors", redirect href containing "login" -> auth message, else "Failed to retrieve RSS from %s: %s"; empty -> "RSS Feed %s was empty"; AttributeError/IndexError -> "Incompatible feed". Missing status counts as 999.
- Each normalised entry is merged with existing DB row by (feed, url): keeps cat, pp, script, priority, rule, state, downloaded_at.

### 2.3 Filter types (`FeedRuleType` :88; `FeedRule.matches` :344; `FeedConfig.evaluate` :514)
Codes: `A` accept (title regex match -> accept, stop), `R` reject (match -> reject, stop), `M` must-match (title does NOT match -> reject), `C` category (entry category present and regex doesn't match -> reject), `<` at-most size (size>0 and `from_units(value) < size` -> reject), `>` at-least size (size>0 and `from_units(value) > size` -> reject), `F` from (reject if season/episode before given `SxxEyy`; unparsable expr -> passes), `S` from-show (accept if title matches show prefix AND season/episode >= SxxEyy; show name = part before the SxxEyy, `.`/`_` -> space, spaces -> `[._ ]+`, regex case-insens), `G` age.
- Rules evaluated in order, disabled (`enabled=="0"`) skipped; first rule returning True (match) or False (reject) stops evaluation; `None` = continue. No rule decided -> not matched (state BAD). Note regex compiled for all non-numeric types (A,M,R,C); for `F/S` pattern `s*(\d+)[ex](\d+)` (case-insens) searched in value.
- Regex vs wildcard (`misc.convert_filter` :370): lowercase+strip; prefix `re:` -> raw regex (rest stripped); else wildcard: escape `\ ^ $ . [ ] ( ) + | { }`, `?` -> `.`, `*` -> `.*`. Compiled case-insensitive; failure -> None (rule with None regex never matches). Search is `re.search` (unanchored).
- Age rule `G`: value `^\s*(<=|>=|=<|=>|[<>])?\s*(\d+)\s*(mo|[ywdhms])?\s*$` (case-insens). Unit default `d`; no comparator = max age. `>`/`>=` = entry must be at least that old (age <= now-delta); `<`/`<=`/bare = no older than (age >= now-delta). Calendar-aware (relativedelta; y, mo). Unparseable -> ignored (passes). Entry with no age -> rule doesn't apply.
- If F/S rules exist and season/episode missing -> derived from title via sorting `BasicAnalyzer` (guessit season_num/episode_num).
- Resolution of category/pp/script/priority (:567-615): `rule category` > `feed default cat` > (indexer cat via `cat_convert` if no default) ; then `cat_to_opts` supplies category pp/script/priority only when neither rule nor entry category exist; rule pp/script/priority override if set (non-"Default"/non-"*"). Normalisation: ""/`*`/`default` -> None; priority -100/"" -> None; pp must be 0..3. `FeedConfig.default_category` is dropped if not a known category (`list_cats(default=False)`).
- `cat_convert` (misc.py:387): indexer cat -> user category via (1) category `newzbin` tags wildcard-match (`^pattern$`, case-insens) in ordered category list; (2) exact case-insens name match; (3) indexer cat startswith user cat; else None.

### 2.4 State machine & dedupe store (the `rss` table)
States (`RSSState`): `G` good/matched, `B` bad/unmatched, `D` downloaded, `X` expired. Unique key (feed,url).
`process_feed(feed, download=False, ignore_first=False, force=False, readout=True)` (:966; serialized by RLock):
1. `first = (not repo.has_feed(feed)) and ignore_first` (very first scan of feed: matches become "starred", not downloaded).
2. Entries from network (`readout=True`) or from DB rows (`readout=False`, re-evaluate cached against new filters, no network).
3. Skip entry if its link already seen this run, or (>1 URI in feed and `is_duplicate`: same title, different URL, size within +/-5% in ANY feed row).
4. `_process_entry` skips rows whose state is D or X (X only re-evaluated when readout). Evaluate; `should_download = (download and not first and not entry.is_starred) or force`; state = D if should_download and matched; G if matched; B otherwise. `initial_scan = (first or was_starred) and state==G` (starred: shown with `*` "skip" in UI, never auto-downloaded). Upsert row (ON CONFLICT(feed,url) DO UPDATE ...; `age` NOT NULL falls back to seen_at).
5. If state D: `flag_downloaded` (downloaded_at=now) and `urlgrabber.add_url(link, pp, script, cat, priority, nzbname=title (None for special sites), nzo_info={RSS: feed}, dup_check=not fetch_duplicates)`.
6. After loop: if any downloaded and `email_rss` and not forced -> `emailer.rss_mail(feed, titles)`. If readout and no fetch errors: `remove_obsolete(feed, new_links, purge_downloaded=True)`: refresh `seen_at=now` for urls still in feed; mark G/B rows not in feed as X; purge: DELETE rows in state X or D (purge_downloaded) with `seen_at < now-7d`.
- Returns de-duplicated list of error strings.
- `clear_downloaded(feed)`: `UPDATE rss SET archived_at=now WHERE feed=? AND state='D'` (hide from UI). `rename(old,new)`: delete conflicts then update feed name. `clear_feed`, `purge_removed_feeds` (startup, drops rows of unconfigured feeds). Legacy import of `admin/rss_data.sab` in migration v8.
- `get_feed_jobs`: `SELECT * FROM rss WHERE archived_at IS NULL [AND title LIKE ?] [AND feed=?] [AND (state=? OR ...)] ORDER BY downloaded_at DESC, age DESC` (archive=True flips to NOT NULL).

### 2.5 Scheduling / "rss_now"
- `RSSReader.run()` (:1239): unless `PAUSED_ALL`: for each feed with `enable`: `process_feed(feed, download=True, ignore_first=True)`; sleep 15 s between feeds (interruptible by shutdown); sets `next_run = now + rss_rate*60` if due.
- Scheduler (`scheduler.py:187-193`): unless a `rss_scan` schedule exists, an interval task "RSS" with random initial delay `randint(0, rss_rate-1)` minutes then every `rss_rate` minutes. 
- `mode=rss_now` (api.py:961, level 2) -> `Scheduler.force_rss()`: cancels the interval task, `next_run = now + rate`, new interval task with delay 0 (runs immediately, asynchronously) every rate minutes. Returns `{"status": true}`.
- Config-driven UI routes (non-API): `/config/rss/*` (save_rss_rate restarts scheduler; add_rss_feed clears prior rows then `process_feed(readout=True, ignore_first=True)`; test_rss_feed same; download_rss_feed `force=True, download=True`; eval_rss_feed `readout=False`; clean_rss_jobs; download (single URL, uses stored cat/pp/script/priority and `dup_check=not fetch_duplicates`, flags downloaded); rss_now; upd_rss_filter; del_rss_filter; toggle_rss_feed; del_rss_feed (also clear rows)). Filter update logic `do_upd_rss_filter` (interface.py:1252): params `feed, index, pp, script, cat, priority, filter_text, filter_type, enabled(default "0"), new_index`; "None" pp->""; ConvertSpecials: None->"None", "Default"->""; if `filter_text` set -> update/append at index, optionally move to new_index, save config; then re-evaluate cached (`readout=False`). API: `mode=set_config&section=rss&keyword=<feed>&filter_action=add|update|delete` + same params (api.py:1457).
- Per-feed job list shape (`GetRssLog`, interface.py:1997-2051): returns three lists (downloaded, matched/G, unmatched/B) of dicts: `url, rule, title, skip ("*" if starred else ""), cat (entry.cat or "Default"), size (int bytes), infourl, baselink (get_base_url(link)), nzbname (""" for special sites else title), size_units (to_units or "-"), age_ms (epoch secs int or ""), age (calc_age short like "3d"/"5h"/"12m", or ""), time_downloaded_ms, time_downloaded (strftime "%H:%M %a %d %b")`. Per-feed config summary adds `count_matched/unmatched/downloaded, filters, filter_states, filtercount, pick_cat, pick_script, link, baselink, uris`.

---
## 3. Scheduler (`scheduler.py`)

### 3.1 Schedule string
Stored in `[misc] schedlines` (list). Line: `<enabled 0|1> <minute> <hour> <days> <action> [args...]`, whitespace-separated, split max 5/6 fields (args may contain spaces: category names). Days: string of digits 1..7 (1=Monday .. 7=Sunday, e.g. `12345`), or `*` (all days) -> parse treats any non-digit string as daily. Minute/hour ints (bad -> warning "Bad schedule %s at %s:%s", skipped).
UI add (`config_scheduling_add`, interface.py:1704): days default `1234567`; arguments lowercased/stripped; `on|enable`->`1`, `off|disable`->`0`; action `speedlimit`: if args empty or has chars outside `0-9kmgtp%.` -> `0`; actions in the fixed action list -> args cleared; action equal to a server name -> `enable_server`/`disable_server` with args=server name depending on args=="1"; `pause_cat`/`resume_cat` keep original case args; unknown -> ignored. New line `"1 <min> <hour> <days> <action> <args>"`. Toggle flips first field; delete removes exact line; each restarts scheduler.

### 3.2 Actions (`load_schedules`, :80-185; `_SCHED_ACTIONS` interface.py:1590)
All executed via daytime tasks on the listed days at (hour,minute) local time:
| action | arg | effect |
|---|---|---|
| resume | - | `scheduled_resume`: `unpause_all()` unless a one-shot pause is active (`pause_end` set) |
| pause | - | `Downloader.pause` |
| pause_all | - | `downloader.pause_all` (pauses downloader and post-processing) |
| shutdown | - | `shutdown_program` |
| restart | - | sets `TRIGGER_RESTART` |
| speedlimit | value (required) | `Downloader.limit_speed(value)` (percent or K/M/G units, `0`=off) |
| pause_post / resume_post | - | PostProcessor pause/resume |
| enable_server / disable_server | server name (required) | set server enable, save config, `update_server` |
| scan_folder | - | `DirScanner.scan` |
| rss_scan | - | `RSSReader.run` (suppresses the default interval RSS task) |
| create_backup | - | `config.create_config_backup` |
| remove_failed / remove_completed | - | `history_remove_failed` (also deletes files, status Failed) / `history_remove_completed` (`DELETE ... status='Completed'`, no archive) |
| enable_quota / disable_quota | - | `BPSMeter.set_status(True/False)` |
| pause_all_low/normal/high, resume_all_low/normal/high | - | `NzbQueue.pause_on_prio/resume_on_prio(LOW=-1,NORMAL=0,HIGH=1)` |
| pause_cat / resume_cat | category (rest of line) | `NzbQueue.pause_on_cat/resume_on_cat` |
Unknown -> warning "Unknown action: %s", skipped. Disabled (`0`) lines are not scheduled.
Built-in tasks added every (re)load: RSS interval (above); if `check_new_rel` != 0: version check single task after 10 min + daily at random h:m; quota reset daily at quota time (`BPSMeter.get_quota`); `midnight_history_purge` 00:00; `midnight_bps` (`BPSMeter.update`) 00:00; `check_server_expiration` 00:00; `check_server_quota` interval every 600 s (start 0). `cfg.rss_rate` change callback sets restart flag; main loop (every 30 s) calls `Scheduler.restart(plan_restart=False)` which stops/starts, re-`analyse`s, reloads.
Other scheduler duties: `plan_resume(minutes)` (one-shot "pause for N minutes": `pause_end = now+N*60`, single task `__oneshot_resume` validates `when` in `(pause_end-5, pause_end+55)`, then `Downloader.pause()`; N<=0 -> unpause_all), `pause_int()` -> "M:SS" string ("0" if none, "-" prefix if negative), `pause_check()` force-resume if timer negative, `plan_diskspace_resume(dir, required)` interval task start 300 s, every 540 s -> resume when free > required & `fulldisk_autoresume`, `plan_required_server_resume(5)`, `plan_server(action, parms, minutes)`.

### 3.3 Startup state resolution (`analyse`, :253; called at `__init__.py:311` with `pause_downloader`)
`sort_schedules(all_events=True)` (:472): for each line (bad lines skipped; `dd=="*"`->`1234567`; non-digit dd skipped) and each day digit compute `then = (d-1)*1440 + h*60 + m`, `dif = then - now_minute_of_week` where now = `weekday*1440 + h*60+m` (Monday=0); negative dif += 10080 (event will recur next week). Events are sorted ascending by dif and applied in that order, so the LAST applied event is the one furthest in the future in the wrap-around, i.e. the most recently passed event; the final state therefore equals the state after the most recent past event. Disabled (`ev[4]=="0"`) skipped. State machine over events: pause->paused=True; pause_all->paused_all=True,pp_pause_event; resume->paused=False,paused_all=False; pause_post/resume_post; speedlimit->value; pause_all_{low,normal,high}/resume_all_*; enable_quota/disable_quota; enable_server/disable_server (servers[name]=1/0). Not tracked: pause_cat/resume_cat/others.
Apply (unless `was_paused`, i.e. started with `-p` or `start_paused`): paused_all -> `pause_all()` else `unpause_all()`; `Downloader.set_paused_state(paused or paused_all)`. Then post-processor pause/resume to match `pause_post`; `limit_speed` if a speedlimit event was seen; `BPSMeter.set_status(quota, action=False)` (default quota=True); servers whose enable differs are set and `update_server`; config saved. `analyse(priority=X)` returns only that priority's paused flag (low/normal/high; others False) - used by queue to decide priority pauses.

---
## 4. URL grabber (`urlgrabber.py`)

- Single worker thread with in-memory queue of `(url, future_nzo)`; at start it enqueues all placeholder jobs from `NzbQueue.get_urls()` (jobs persisted with futuretype=True, status Grabbing).
- `add_url(url, pp, script, cat, priority, nzbname, password, nzo_info, dup_check)` (:412): refuse non-http(s) (prefix `http`, case-insens) -> NO_FILES_FOUND. Sanitise cat/pp/script (`cat_pp_script_sanitizer`). Creates placeholder NzbObject with `filename = "Trying to fetch NZB from <url>"`, futuretype, status `Grabbing`, url; duplicate rejection -> ERROR (or fail_to_history on NzbRejectToHistory). Queue add + `URLGrabber.add`. API `mode=addurl&name=<url>` returns `{status, nzo_ids}`.
- Loop (`run`, :82): skip/re-queue (sleep 1 s) if `url_wait` in future or job Paused; drop if job removed from queue; `url = url.replace(" ", "")`.
- Request (`_build_request`, :351): userinfo in URL is stripped and sent as `Authorization: Basic base64(user:pass)` (only if both present); headers `User-Agent: SABnzbd/<ver>`, `Accept-encoding: gzip`; urllib `urlopen` (follows redirects, default/global timeout, HTTPS verification per `enable_https_verification`).
- Request exception classification (message lowercased): contains `certificate_verify_failed`/`certificateerror` -> fail, no retry: "Server %s uses an untrusted HTTPS certificate - https://sabnzbd.org/certificate-errors"; "nodename nor servname provided" -> "Server name does not resolve" no retry; "401"/"unauthorized" -> "Unauthorized access" no retry; "404" -> "File not on server" no retry; HTTPError with `Retry-After` header -> wait = int(header); anything else -> retry.
- Response headers processed (case-insens, empty skipped): `Content-Encoding: gzip` -> gunzip body (failure only logged, body used as-is); `category_id` or `x-dnzb-category`: if job cat is None/"*", map via `cat_convert`; `x-dnzb-moreinfo` -> nzo_info.more_info; `x-dnzb-name` -> filename (append `.nzb` if missing); `x-dnzb-propername`, `-episodename`, `-year`, `-failure`, `-details`, `-password` -> nzo_info keys propername, episodename, year, failure, details, password; `Retry-After` -> wait seconds; `Content-Disposition` (only if filename not yet set and contains "filename"): parsed via email `Message("Content-Disposition: attachment; "+value).get_filename()` then basename, `lstrip(".")`, strip; empty -> none.
- If `wait` (Retry-After): retry after `wait` s. Else `_analyse`: non-200 or no response -> retry after `60 * (url_tries + 1)` s (DEF_NETWORKING_TIMEOUT=60).
- `add(url, nzo, when)`: increments `url_tries`; if `url_tries > max_url_retries` (default 10, min 1) -> fail "Maximum retries"; sets `url_wait = now+when`.
- Filename fallback: basename of unquoted URL path (`get_filename`); if URL was redirected and original ext not in `.nzb,.gz,.bz2,.zip,.rar,.7z`, use final URL's basename. If filename contains `&nzbname=`, take text after it. If body contains `<nzb` and ext != .nzb -> append `.nzb`. Sanitize filename; empty -> generated `url<id>` in future dir. Body written to `<admin>/future/<filename>` then removed after processing.
- Not a read error: `IncompleteRead/IOError` -> fail "Server could not complete request".
- Valid ext (`.nzb .gz .bz2 .zip .rar .7z`): `add_nzbfile(path, pp,script,cat,priority,nzbname=custom_name,nzo_info,url,keep=False,password,nzo_id=<placeholder id>, dup_check = (duplicate != DUPLICATE_IGNORED))`. Results: RETRY -> retry after 300 s ("Incomplete NZB"); ERROR -> fail_to_history; PREQUEUE_REJECTED -> silently discard; NO_FILES_FOUND -> fail "Empty NZB file <filename>". Unknown extension -> retry after 30 s (counts toward max retries).
- `fail_to_history` (:311): job `filename=final_name=url` (or `"<custom_name> - <url>"`), unpack_info: "RSS"=feed (unique) if from RSS, "Source"=url and msg; `fail_msg = "URL Fetching failed; <msg>"` (or "Unusable NZB file" if content); notification `send_notification("URL Fetching failed; ", "<msg>\n<url>", "failed", cat)`; if `email_endjob > 0` -> badfetch email; then `NzbQueue.fail_to_history(nzo)` -> history row with `report="future"` (retry button) status Failed.
- Archive/NZB parsing details (`nzbparser.add_nzbfile`): ZIP/RAR/7z archives: all `*.nzb` entries each become a job (nzbname only kept if exactly one); no NZB inside -> NO_FILES_FOUND; unreadable -> RETRY; success deletes archive unless keep. Single files: first 2 bytes `1f 8b` -> gzip, `BZ` -> bz2, else plain (compression-in-disguise). Filename prefix `{{Category}}` sets category when none given (`name_to_cat`).

---
## 5. Directory scanner / watched folder (`dirscan.py` = `dirscanner.py`)

- Config: `dirscan_dir` (path, empty = off; rooted at HOME), `dirscan_speed` (seconds, default 5, 0..3600; 0 = no periodic scan). Changing either restarts the scanner task and clears bookkeeping (for dir change).
- Thread with asyncio loop. `scanner()` loop: stops if speed==0 or dir empty; each iteration `scan_async` then sleep `dirscan_speed`. `mode=watched_now` (level 2) / schedule `scan_folder` -> `scan()` runs an immediate async scan. Skipped entirely while `PAUSED_ALL`. A lock prevents concurrent scans.
- Listing (`get_suspected_files`): `os.scandir(folder)`; entries in `ignored` yielded as present only; directories: only recursed (one level) if `entry.name.lower()` is a configured category name (`config.get_categories()` keys, lowercase) -> that subfolder name becomes `catdir`; other dirs ignored. Files: valid extension set `.nzb .gz .bz2 .zip .rar .7z` (`get_ext` lowercase, includes the dot); others added to `ignored`. Files in `suspected` whose (inode,size,mtime,ctime) changed are removed from suspected (retry).
- Candidate with `st_size > 0` not in ignored/suspected -> `when_stable_add_nzbfile`: wait up to 3 x 1 s polls; needs two consecutive equal stat tuples (inode,size,mtime,ctime) else give up (retried next scan). Then `add_nzbfile(path, catdir=catdir, keep=False)` (file is deleted on success/error-by-default `keep=False`; archives handled as in 4; category from catdir, else `{{cat}}` filename prefix). Result: RETRY/ERROR -> remembered in `suspected` (retried only when file changes); OK -> reset `error_reported`; any other (NO_FILES_FOUND, rejected) -> `ignored`.
- Bookkeeping removal: after each scan, paths not on disk are dropped from `ignored` and `suspected`. Persisted to `admin/watched_data2.sab` as pickle `(dirscan_dir, ignored, suspected)`; discarded if dir differs (on `save_state`).
- Missing folder: error "Cannot read Watched Folder %s" logged once (`error_reported`).
- Category applies `pp/script/priority` from category via NzbObject creation (not in dirscanner).

---
## 6. Notifications (`notifier.py`, `emailer.py`)

### 6.1 Dispatch (`send_notification(title, msg, type, job_cat=None, actions=None)`, :161)
Types (key -> label): `startup` Startup/Shutdown, `pause_resume` Pause/Resume, `download` Added NZB, `pp` Post-processing started, `complete` Job finished, `failed` Job failed, `warning`, `error`, `disk_full`, `quota`, `queue_done` Queue finished, `new_login` User logged in, `other` Other Messages. Notification actions: `open_folder`, `open_complete`, `open_update_page`.
Category filter `check_cat(section, job_cat)`: passes if `job_cat` falsy, else `<section>_cats` == ["*"] or contains job_cat. Prio gate `check_classes`: option `<section>_prio_<type>` > 0.
- ncenter (macOS only, `ncenter_enable` default true on macOS): needs prio gate + cat; native macOS notification (title, subtitle=type label, msg, one button).
- acenter (Windows toast; default on Windows; skipped as Win service): prio gate + cat.
- prowl (`prowl_enable`, requires `prowl_apikey`): thread; request `GET https://api.prowlapp.com/publicapi/add?apikey=K&application=SABnzbd&event=<urlenc(type label)>&description=<urlenc(msg)>&priority=<prio>`; sent only if `prowl_prio_<type>` > -3 (numeric -3..2; force -> 0). Defaults: startup/download/pause_resume/pp/new_login/warning/error/queue_done -3, complete 0, failed 1, disk_full 1, quota 0, other 0.
- pushover (`pushover_enable`, `pushover_token` required, `pushover_userkey`, `pushover_device`, `pushover_emergency_retry` 60, `pushover_emergency_expire` 3600): POST form to `https://api.pushover.net/1/messages.json` fields token,user,device,title(type label),message,priority; priority 2 adds retry+expire; sent if -3 < prio < 2 or ==2 (-3 = off); non-200 -> error. Defaults: startup -3, download -2, pause_resume -2, pp -3, complete -1, failed -1, disk_full 1, quota -1, new_login -3, warning 1, error 1, queue_done -3, other -1. Test (`force`): prio 1.
- pushbullet (`pushbullet_enable`, `pushbullet_apikey`, `pushbullet_device`; per-type bool `pushbullet_prio_<type>`): POST `https://api.pushbullet.com/v2/pushes` JSON `{"type":"note","device":dev,"title":"SABnzbd: <label>","body":msg}` header `Authorization: Bearer <key>`.
- apprise (`apprise_enable`, `apprise_urls` newline/comma list, `apprise_target_<type>` override URL string, `apprise_target_<type>_enable`): fires only if per-type enable bool is set; target empty -> use `apprise_urls` (if none: warning "Failed to send Apprise message - no URLs defined"); title = given title, body_format TEXT; NotifyType: startup/pause_resume/download/pp/queue_done/new_login/other=INFO, complete=SUCCESS, failed/error=FAILURE, warning/disk_full/quota=WARNING. App id "SABnzbd". Enable defaults: complete/failed/quota/new_login/other true; others false (NB option name for queue_done enable is `apprise_target_queue_done_enable`).
- nscript (`nscript_enable`, `nscript_script`, `nscript_parameters`, per-type bool prio): runs script from `script_dir` with env `SAB_NOTIFICATION_TYPE`-style fields (`notification_type`, `notification_title`="SABnzbd: <label>", `notification_message`, `notification_parameters`) via `create_env(extra_env_fields)` (env vars get `SAB_` prefix uppercased); non-zero exit -> error message.
- ntfosd (Linux notify2, needs DISPLAY, default on for non-Win/mac): prio gate + cat.
- Bool defaults for ncenter/acenter/ntfosd/pushbullet/nscript prio_*: complete, failed, disk_full, quota, other = true; startup, download, pause_resume, pp, new_login, warning, error, queue_done = false.
- Test endpoints (level 3): `test_email, test_windows, test_notif, test_osd, test_prowl, test_pushover, test_pushbullet, test_apprise, test_nscript` using posted params, title "SABnzbd", msg "Test Notification", type "other", force.

### 6.2 Events that fire (callers)
- startup: "SABnzbd %s started" (SABnzbd.py:1255, not when autorestarted), "Shutting down" (downloader.py:1056), "SABnzbd shutdown finished" (:1349).
- pause_resume: "Paused"/"Resuming" (downloader.py:436,447).
- download: "NZB added to queue", nzo.filename (nzbqueue.py:370).
- pp: "Post-processing", name (postproc.py:461).
- complete: "Download Completed", name, with `open_folder` action (postproc.py:1192); failed: "Download Failed", name (postproc.py:698,746,756,1198) and URL fetch failure (urlgrabber).
- queue_done: "SABnzbd"/"Queue finished" with `open_complete` action when queue empty (postproc.py `handle_empty_queue`).
- disk_full: "Too little diskspace forcing PAUSE" (assembler.py:446) + disk full email.
- quota: quota spent / 75%/90% warnings (bpsmeter.py:463-488), server quota reached (downloader.py:1121), "Downloading resumed after quota reset".
- new_login: "User logged in" after successful web login.
- warning/error: GUIHandler on every WARNING/ERROR log record (SABnzbd.py:178), deduped: no new notification from same `filename+lineno` origin within 60 s.
- other: "Update Available!" version check (misc.py:577).

### 6.3 Email (`emailer.py`)
Config (`cfg.py:626-636`): `email_server` (host[:port], default port 25), `email_to` (list), `email_from`, `email_account`, `email_pwd`, `email_endjob` (0 off, 1 always, 2 only on errors), `email_full` (disk full), `email_rss`, `email_cats` (default ["*"]), `email_dir` (custom templates dir).
- Transport (`send_email`, :54): empty message skipped; require server, to, from. Try `SMTP_SSL(server,port)`; on failure plain `SMTP`; if EHLO advertises STARTTLS -> `starttls()`; if account and pwd non-empty -> login; `sendmail`. Return messages: "Failed to connect to mail server", "Failed to initiate TLS connection", auth errors, "Email succeeded" etc.
- Templates (Cheetah, directives `<!--# ... #-->`): `email/email-en.tmpl`, `rss-en.tmpl`, `badfetch-en.tmpl`. Lookup: if `email_dir` exists, all `<prefix>-*.tmpl` in it; else `<prog>/email/<prefix>-<language>.tmpl` falling back to `-en`. One mail per recipient; header block (lines `Key: value` until first empty line) parsed into real headers, body after; CRLF line endings; Date header `Dow, D Mon YYYY HH:MM:SS +0000`.
- Common template vars: `to`, `from`, `date`. 
  - end-of-job (`endjob`, prefix `email`; sent from postproc when `email_endjob` 1, or 2 and unpack/par/script/unwanted failure; skipped when job category not in `email_cats`): `status` (bool ok), `name`, `path`, `msgid` (""), `stages` (ordered dict: translated stage name -> list of lines, `<br/>` and newlines split into lines; if failed w/ fail_msg a "Failed" stage first), `script`, `script_output`, `script_ret`, `cat`, `size` (`to_units(bytes)+"B"`), `end_time` (`%Y-%m-%d %H:%M:%S` local). Subject `SABnzbd has completed|failed job $name`; headers X-priority 5, X-MS-priority 5. Body see `email/email-en.tmpl` (summary, "Finished at", "Downloaded", per-stage results, script output section, "Enjoy!"/"Sorry!").
  - rss (`rss_mail(feed, jobs)`): vars `amount`, `feed`, `jobs` (titles); subject "SABnzbd has added $amount jobs to the queue".
  - badfetch (`badfetch_mail(msg,url)`): vars `url`, `msg`; subject "SABnzbd failed to fetch an NZB".
  - diskfull: hardcoded text mail "Subject: SABnzbd reports Disk Full" when `email_full`.

---
## 7. Security and web auth (`security.py`, `sessionstore.py`, `interface.py`)

### 7.1 Credentials & keys
- `username`, `password` (config; login required iff both non-empty; `login_configured`). `api_key`, `nzb_key`: uuid4 hex (32 chars), generated on first run (cfg default). Regenerate: `mode=config&name=set_apikey|set_nzbkey` (level 3, returns `{apikey|nzbkey}`). `--no-login` CLI clears username/password for the run.
- `mode=auth&key=` returns `auth: "apikey"|"nzbkey"|"badkey"` (empty key -> "apikey"); `mode=version` and `mode=auth` need no key (but still pass exposure check, level 1).

### 7.2 inet_exposure (`cfg.py:441`, default 0; `check_access`, security.py:197)
Required access type per route: nzb=1, api=2, full_api=3, webui=4 (default for pages), "login-protected webui for external"=5; type 6 = "local only" probe. Rule: allowed if `access_type <= inet_exposure`; otherwise allowed only if client address is loopback or "local" (`is_local_addr`) after proxy resolution; unresolvable client (forwarded headers from untrusted peer) -> denied. Levels meaning: 0 local only; 1 external may use nzb-adding api calls (`addfile, addlocalfile, addurl, version, auth`); 2 + read/most api calls (queue/history/pause/resume/status/rss_now/test of read ops etc.); 3 + full api (config get/set/del, shutdown, restart, showlog, sessions, test_*, browse, nzbsearch, reset_quota, set_apikey...); 4 + web UI pages (still gated by login when username/password are set); 5 = web UI for external only with login enforced even when `login_bypassed` would otherwise apply (see 7.4). Pages default `access_type=4`; `/api` route registered with 1 and refined per call (`check_apikey` uses `entry.access_level`).
- Per-call levels: see `api.py:1224-1315`: level 1: addfile, addlocalfile, addurl, version, auth. level 2: server_stats, translate, retry, cancel_pp, switch, change_cat/script/opts, fullstatus, get_files, move_nzf_bulk, pause, resume, warnings, scriptlog, get_cats, get_scripts, disconnect, watched_now, resume_pp, pause_pp, rss_now, nzbsearch/caps, retry_all, all `queue*`, `history*`, `status*`, config speedlimit/set_pause. level 3: get_config, set_config, set_config_default, del_config, shutdown, showlog, sessions(+delete,delete_all), restart, restart_repair, gc_stats, eval_sort, nzbsearch, browse, reset_quota, test_*, config set_apikey/set_nzbkey/regenerate_certs/test_server/test_indexer/create_backup/purge_log_files. level 4 fallback for unknown mode (`_API_UNDEFINED`). `config_locked` calls (`set_config`, `set_config_default`, `del_config`, and every `mode=config&name=*`) return error when `config_lock` is on; page routes with `check_configlock` return 403 "Access denied - Configuration locked".
- Denials: 403 plain text; body empty unless `api_warnings` (default true): messages "External internet access denied - https://sabnzbd.org/access-denied", "API Key Required", "API Key Incorrect", "Access denied - Hostname verification failed: https://sabnzbd.org/hostname-check", "Access denied - Missing or invalid session token, reload the page and try again", "Access denied - The apikey is only accepted on /api, use the matching api-call instead of this page"; 401 "Session expired, reload the page".

### 7.3 Local ranges & proxies (`misc.py:1385-1550`)
- `is_local_addr(ip)`: if `local_ranges` set: ip in any of them; else `is_lan_addr`: 10/8, 172.16/12, 192.168/16, 169.254/16, fc00::/7, fe80::/10 (IPv4-mapped IPv6 unwrapped first). Loopback (127/8, ::1) always allowed (`is_loopback_addr`).
- `local_ranges` entries: CIDR, netmask form, bare address, or legacy prefix "192.168.1." (-> /24; each dotted part adds 8 bits, IPv6 each group 16 bits, pad zeros).
- `verify_xff_header` (default true) with `xff_trusted_hosts` (default: loopback + LAN ranges within `local_ranges`/LAN; if set: loopback + the listed): uvicorn ProxyHeaders resolves X-Forwarded-For only from trusted peers. `Forwarded` (RFC 7239) not supported -> refusal. X-Forwarded-For from untrusted peer or when verify is off -> request not resolvable -> external access denied. Log line format `host:port [(X-Forwarded-For: chain)] [(via peer)] [<User-Agent|->]`.

### 7.4 Login, sessions, cookies
- Bypass (`login_bypassed`): no username/password configured, OR `inet_exposure == 5` and the client passes `check_access(type 6)` (i.e. is local).
- `POST /login` (no CSRF check, no login check): form `username` (stripped), `password`, `remember_me`. Constant-time compare of both. Brute-force limit: 5 failures per client IP -> 429 + `Retry-After` for 300 s (cooldown renewed per failure, monotonic clock; cleared on success), message "Too many failed login attempts, try again later.". On success: new session, redirect `/`, send notification type `new_login`. Failure message "Authentication failed, check username/password.", warning log.
- Session: token `secrets.token_urlsafe(32)`, cookie `sabnzbd_user`, `HttpOnly`, `SameSite=Strict`, `Path=/`, `Secure` when request scheme is https, `Max-Age` 90 days only if remember_me else session cookie. Server stores only `sha256(token)` in `admin/sessions.sab` (pickle `(2, {hash: {created, expires, last_seen, cred_fingerprint, ip, user_agent[:200]}})`). Expiry: idle 14 days (`expires = now+14d`), absolute max 90 days from created, extended on use but only persisted when it buys > 1 day; `cred_fingerprint = sha256("username:password")` - changing credentials invalidates all sessions. `last_seen/ip/ua` updated in memory per request. Public id = first 16 hex of the hash.
- `/logout` POST only: delete session, clear cookie. API `mode=sessions` (list: id, created, last_seen, expires, ip, user_agent sorted by last_seen desc), `sessions&name=delete&value=<id>`, `name=delete_all` (level 3).
- A second signed cookie `sabnzbd_flash` (Starlette SessionMiddleware, SameSite=lax, random key per run) carries one-shot RSS flash messages only.

### 7.5 API auth (`check_apikey`, interface.py:243)
Order: (1) access level check for the call (above); (2) `mode in (version, auth)` -> allowed; (3) valid session cookie (or login bypassed) AND header `X-SABnzbd-CSRF` equal to session CSRF token -> allowed; (4) `apikey` param: for level-1 calls `nzb_key` OR `api_key` accepted, else only `api_key` (constant-time) -> allowed, else 403 "API Key Incorrect" (warning logged); (5) cookie or stale CSRF header present -> 401 "Session expired, reload the page" (if session invalid/stale token) else 403 missing session; (6) else 403 "API Key Required". `apikey` is only accepted on `/api`; on page routes -> 403 "The apikey is only accepted on /api...". Params for `/api` merge query + form body (body wins), `mode,name,value,value2,value3,start,limit,search` collapse to first value.
### 7.6 CSRF
Token = `hmac_sha256(per-process random 32-byte key, identity).hexdigest()` where identity = the session cookie value, or constant `"anonymous"` for login-bypassed requests. Required on every page POST (header `X-SABnzbd-CSRF` or form field `csrf_token`), except `/login` and `/api` (api uses 7.5). Mismatch -> 403 (stale: log info; token regenerated each restart).
### 7.7 Host check (DNS rebinding, global middleware `HostnameCheckMiddleware`)
Skipped when login configured. Otherwise Host header required; strip `:port` (`:[0-9]+$`), lowercase; allow: `localhost`, any IPv4 literal, bracketed IPv6 literal, names in `host_whitelist` (lowercase list; initial migration adds machine hostname), names ending `.local`/`.local.`; else 403 (message only if api_warnings). 
### 7.8 Other headers/routes
`X-Frame-Options: SAMEORIGIN` on all responses when `x_frame_options` (default true). `/robots.txt` -> `User-agent: *\nDisallow: /\n`. `/description.xml` only for LAN clients (SSDP), else 404. Unknown URLs 404 -> redirect `/`. Static mounts `/static`, `/staticcfg`, `/wizard/static` with `Cache-Control: public, max-age=31536000, immutable`. Gzip middleware min 1000 bytes level 2. If `url_base` set, app served under it and also at `/`. `/shutdown` POST-only. `/log` POST. Request logging at debug if `api_logging` (default true).
### 7.9 HTTPS
`enable_https` (default false), `https_port` (empty = same as web port; if web_port == https_port and enable_https, HTTPS is disabled with error "HTTP and HTTPS ports cannot be the same"), `https_cert`/`https_key` (defaults `server.cert`/`server.key` relative to admin_dir), `https_chain` (optional). On start if enabled and cert or key missing -> generate: RSA 2048 key (PEM TraditionalOpenSSL, no encryption), self-signed cert valid 3560 days, SHA256, subject `L=SABnzbd, O=SABnzbd`, SAN: DNS `localhost`, DNS hostname, IP 127.0.0.1, ::1, local LAN IPv4; BasicConstraints CA=false critical (`utils/certgen.py`). If still missing or `SSLContext.load_cert_chain` fails -> warning, https disabled and config updated. With a separate https port both ports are served (HTTPS on https_port, plain HTTP on web port). Cookies get `Secure` when scheme https. `mode=config&name=regenerate_certs` overwrites only default paths, sets restart-required.

---
## 8. Startup, CLI, layout (`SABnzbd.py`, `__init__.py`)

### 8.1 CLI flags (getopt `"phdvncwl:s:f:b:2:"`, print_help :200)
`-f/--config-file <ini>` (path to ini or folder; `evaluate_inipath`: dir -> `<dir>/sabnzbd.ini`; existing file or `.bak` -> it; else if basename has a dot at index>=1 -> that file else `<path>/sabnzbd.ini`), `-s/--server host[:port]` (IPv6 `[::]:8080` ok; via `split_host`), `-l/--logging -1..2` (-1 off, 0 least, 1 default, 2 most; stored), `-w/--weblogging` (uvicorn access log to `logs/access.log`), `-b/--browser 0|1` (stored), `-n/--nobrowser`, `-d/--daemon` (Unix: fork; disables browser), `--pid <dir>` (pid file `<dir>/sabnzbd-<port>.pid`, path must start with `/`), `--pidfile <file>` (absolute path), `-h`, `-v/--version`, `-c/--clean` (delete admin `*.sab` and everything in log dir except rss data), `-p/--pause` (start paused), `--repair` (add orphans, implies pause), `--repair-all` (reconstruct queue, implies pause), `--https <port>` (also enables https), `--ipv6_hosting 0|1` (stored), `--inet_exposure 0..5` (stored via cfg set, applied after start-up checks), `--no-login`, `--log-all`, `--disable-file-log`, `--console`, `--new` (skip "already running" detection), `--autorestarted` (internal), Windows service options. Non-flag args with ext in `.nzb .gz .bz2 .zip .rar .7z` are nzb files: if an instance is running on that port they are uploaded to it (`upload_file_to_sabnzbd`, `mode=addfile`) and the process exits 0, else added after start. Bad flag -> help, exit 2. Restart argv preserved: `-d, -f, --console, --https, --pid, --pidfile` (+`-p` if paused, `--autorestarted`).

### 8.2 Directory layout
- Ini: `-f` location else `DIR_LCLDATA/sabnzbd.ini` (Linux `~/.sabnzbd`, macOS `~/Library/Application Support/SABnzbd`, Windows `%LOCALAPPDATA%\sabnzbd`; daemon-on-Windows uses program dir). If ini is elsewhere, `DIR_LCLDATA` = ini dir and `DIR_HOME` = ini dir. `.bak` backup of ini used if main missing. New ini: `__version__=19\n[misc]\n[logging]\n` with umask 077.
- Relative roots: HOME for `download_dir` (`Downloads/incomplete`), `complete_dir` (`Downloads/complete`), `script_dir`, `email_dir`, `dirscan_dir`, `backup_dir`, `password_file`; LCLDATA for `admin_dir` (`admin`), `log_dir` (`logs`), `nzb_backup_dir`. Cert files relative to admin dir.
- Admin dir files: `history1.db` (+`-wal`,`-shm`), `totals10.sab` (bps), `queue10.sab`, `postproc2.sab`, `rss_data.sab` (legacy), `watched_data2.sab`, `sessions.sab`, `server.cert`, `server.key`, `future/` (URL-fetch temp NZBs), per-job `__ADMIN__` dirs inside incomplete jobs, `repair-all.sab` (marker), pickle (HIGHEST protocol) for `.sab` files via restricted unpickler.
- Logs: `<log_dir>/sabnzbd.log` rotating (`max_log_size` default 5 MiB, `log_backups` 5), `sabnzbd.error.log` (daemon stdout/stderr; truncated if > max size), `access.log` rotating (uvicorn, `-w`). Format: `"%(asctime)s::%(levelname)s::[%(module)s:%(lineno)d] %(message)s"` (asctime `YYYY-MM-DD HH:MM:SS,mmm`). Levels: log_level -1 FATAL, 0 WARNING, 1 INFO, 2 DEBUG. GUI warning handler keeps last 20 warnings/errors (`MAX_WARNINGS`) with `{type,text,time,origin}` and format `time\nlevel\nmsg`. Console logging only when not daemon (and not frozen GUI). Startup log lines: version, exe path, args, ini path, etc.
- Daemon (`daemonize`): double fork, `setsid`, chdir program dir, umask 077 (keeps if stricter), stdin /dev/null, stdout/stderr -> `logs/sabnzbd.error.log`. Refuses to fork without a log dir.

### 8.3 Port/host selection (`get_webhost` :~365, `main`)
Defaults host `127.0.0.1` (DEF_HOST), port 8080 (DEF_PORT), `ipv6_hosting` false. Host rules: `0.0.0.0` all IPv4; `::` all IPv6 (dual-stack where available); `""` -> hostname/numeric LAN IP; `localhost` -> `127.0.0.1` on Linux (if both v4/v6 loopback exist) and macOS; bracketed ipv6 stripped for lookups; unresolvable host -> `0.0.0.0` unless localhost. `all_localhosts()`: `127.0.0.1` plus `::1` (only if `ipv6_hosting` and resolvable): when host is `localhost` or `0.0.0.0` and both exist, bind a second socket (0.0.0.0 pairs with `::1`).
Port checks: `port_is_free` = actually bind+listen with SO_REUSEADDR (not on Windows) then close (`misc.py:801`). If taken: probe for running SABnzbd via `<url>/api?&mode=version` (version regex `\d+\.\d+\.` or equals our version), upload nzbs or open browser then exit 0; else if `fixed_ports` true -> abort with error (exit 2); else `find_free_port` (try current, +5 up to 10 tries, ports 1..49151) and save new port in config. `fixed_ports` set true after first successful selection. Permission or address-not-available errors abort immediately (panic dialog). Daemon mode only checks and aborts. Sockets pre-bound (`bind_web_socket`, IPV6_V6ONLY=0 for `::`, `listen(SOMAXCONN)`) and handed to uvicorn (proxy_headers disabled; own ProxyTrustMiddleware). Server runs in a thread, startup timeout 30 s.
Startup order (main): parse CLI -> locate ini -> read config -> host/port/https decision -> daemonize/logging -> `sabnzbd.initialize()` (folders created, callbacks, thread objects constructed, queue loaded, `Scheduler.analyse`) -> find unrar/par2/7z -> HTTPS cert prep -> bind sockets, start web server -> `pid_file()` write (`"%d\n"`) -> `sabnzbd.start()` (postproc, cache, assembler, downloader, scheduler, dirscanner, urlgrabber) -> add CLI nzbs -> browser launch + startup notification -> delayed startup thread (history purge, rss purge, fs checks, SSDP/Bonjour if not localhost-only & `enable_broadcast`).
Main loop (wakes every 3 s or on notify): loglevel change apply; every 30 s: keep_awake, `Scheduler.restart(False)`, save config if dirty, `check_all_tasks` (crashed PostProcessor/Downloader/Assembler -> auto restart w/ `--autorestarted`; DirScanner, URLGrabber, Scheduler restarted in place); every 300 s: `gc.collect()`; handle `TRIGGER_RESTART`.

### 8.4 Signals, shutdown, restart
SIGINT/SIGTERM -> `shutdown_program()` (logs "Signal %s caught, saving and exiting..."). `shutdown_program`: guarded by non-blocking lock; `halt()` (stop RSS, URLGrabber, DirScanner, Downloader, Assembler, ArticleCache, PostProcessor each join(3s); `save_state()` = config, article cache, queue, bps, dirscan, postproc, sessions; abort scheduler; close DB pool); stop web server; set `SABSTOP`, wake main loop. Exit via `os._exit(0)`, pid file removed, "shutdown finished" notification. Restart: `TRIGGER_RESTART` (from `mode=restart`, schedule `restart`, `url_base` change, crashed threads) -> shutdown then re-exec same interpreter (`os.execv`) with `RESTART_ARGS` (+`-p`/`--autorestarted`); optionally restores config backup (`RESTORE_DATA`). `mode=restart_repair` writes `repair-all.sab` marker first (checked by `check_repair_request` at init -> repair=2, paused). `mode=shutdown` (level 3) -> `halt_and_shutdown` before replying. Config changes needing restart set `RESTART_REQ` (web_host, web_port, log_dir, https_*, enable_https, socks5_proxy_url) while `url_base` triggers an immediate restart.
Exit codes: 0 normal/handed to running instance, 1 template missing / forbidden fork / bad `-l`, 2 bad options, cannot write logfile, web interface failure, ini problems.

### 8.5 Version check (`misc.py:496`)
`check_new_rel` (0 off, 1 final, >1 also test releases): fetch `https://sabnzbd.org/latest.txt` (whitespace-split: label, url, [testlabel, testurl]); `convert_version`: regex `(\d+)\.(\d+)\.(\d+)([a-zA-Z]*)(\d*)` -> `major*1_000_000 + minor*10_000 + patch*100 + cand` where final = +99, rc = 80+n, beta = 40+n, alpha = n; test flag true for non-final. Newer final -> `NEW_VERSION=(label,url)`; if running a test version and newer test exists -> test label. If any: notification type `other` "Update Available!" with `open_update_page` action. Scheduled 10 min after start and daily at a random time.

### 8.6 NZB search (`nzbsearch.py`)
Indexers: `[indexers]` sections with `host, api_key, api_path (default /api), enable (default true), notes`. Base URL gets `https://` if no scheme; endpoint `<host>/<api_path or "api">`; requests use `User-Agent: SABnzbd/<ver>`, 15 s timeout, TLS verify per `enable_https_verification`. Search: `GET ?apikey=..&t=search&q=<text>&cat=<ids comma>&limit=100&extended=1&o=xml` (empty params omitted). XML `<error description=..>` root -> failure. Items under `channel/item`: `attr name/value` pairs (any namespace), link=`<link>`; enclosure url/length override link/size; details=`<comments>` if http(s); date = attr `usenetdate` else `pubDate` (RFC 2822; unknown -> 1970-01-01 shows ""), `password` attr not in ("", "0") -> true; category=`<category>`; total from `channel/{*}response@total`. Results merged across enabled indexers (sorted by name, queried concurrently, failures logged and skipped), sorted newest first; `total_available` = sum of reported totals (or counts). API `mode=nzbsearch&search&cat` (level 3) -> `{"nzbsearch": {query, results:[{title,url,baselink,size_str,age(calc_age),category,details_url,password}], total, total_available}}`; `name=caps` -> merged Newznab category tree of fixed top levels 1000 Console,2000 Movies,3000 Audio,4000 PC,5000 TV,6000 XXX,7000 Books,8000 Other with subcats from each indexer's `t=caps` (cached until indexer config changes; not cached if all fail) plus configured indexers. Test: `t=caps` then `t=search&limit=1&o=xml`.
