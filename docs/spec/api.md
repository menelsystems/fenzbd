# SABnzbd HTTP API compatibility spec

> Written in our own words from reading SABnzbd's behaviour. `file:line` references point into the
> SABnzbd source tree used for comparison and are kept for traceability only; no SABnzbd code is
> reproduced here, and fenzbd contains none.

Source: sabnzbd (Starlette/uvicorn era, copyright 2007-2026). Paths: `A` = `sabnzbd/api.py`, `I` = `sabnzbd/interface.py`,
`S` = `sabnzbd/security.py`, `C` = `sabnzbd/constants.py`, `M` = `sabnzbd/misc.py`, `T1` = `tests/test_functional_api.py`,
`T2` = `tests/test_api_and_interface.py`, `T3` = `tests/test_interface.py`, `TV` = `tests/data/tavern/*.yaml`.
Line numbers are `file:line`. This version has NO callback/JSONP support and NO `output=text`: anything other than `output=xml` renders JSON.

## 1. Routing and auth

### 1.1 Route
- Single endpoint `/api` (I:529), methods GET and POST (default `methods=("GET","POST")`, I:157). Also served under `<url_base>/api` when `url_base` is set (I:2580-2582). Unknown URLs: 302 redirect to `/` (I:2545).
- Params: `ParamsMiddleware(merge_query=True)` (I:179, I:338-363). Query string and form body (urlencoded or multipart) are MERGED; body wins per key; query values added for keys the body lacks. A bodyless POST uses the query only. Form is only parsed if POST with content-type starting `application/x-www-form-urlencoded` or `multipart/form-data` (I:332).
- Keys `mode, name, value, value2, value3, start, limit, search` collapse to FIRST value when repeated (I:329, I:360). Other keys (`keyword`, uploads) keep all values (`getlist`). (T2 TestGetRequestParams)
- Dispatch key = `(mode, name)`; `name` empty = mode entry which is also fallback for unknown `name` (A:148-158). Unknown mode -> `_API_UNDEFINED` (level 4, handler returns error "not implemented") (A:1221, A:1094). Empty/missing mode likewise.
- When a call is routed on mode+name, handler gets `value` as its first arg. When routed on mode alone (name == ""), the handler's first arg is `name` (so `addurl`, `addfile`, `addlocalfile`, `browse`, `warnings`, `move_nzf_bulk`, `retry`, `cancel_pp`, `translate` read `name`).
- Multipart file upload: `addfile` reads the file from form field named `name` OR `nzbfile` (A:375-380): if `name` is not a file upload, falls back to `nzbfile`. File must have a non-empty `filename`. `retry` likewise reads optional new NZB from `name` or `nzbfile` (A:400).
- Handlers that are sync run in a threadpool; coroutine handlers (shutdown, restart, restart_repair, nzbsearch*) run on the loop.

### 1.2 Access levels per call (`ApiEntry.access_level`, A:1225-1314)
Level semantic (S:197-204): 1=nzb (addfile/addurl/addlocalfile/version/auth), 2=api, 3=full_api, 4=webui, 5=webui with login for external, 6 = "external-login test" internal only.
- `check_access(request, level)`: allowed if `level <= cfg.inet_exposure` (default 0, S:206); else only if client IP is loopback or "local" (`local_ranges` if set, else RFC1918/LAN ranges; M:1489). Failure -> 403 PlainText body `External internet access denied - https://sabnzbd.org/access-denied` (+ ` - <reason>` for unresolved X-Forwarded-For) (I:137, I:471-475).
- Level table:
  - 1: addfile, addlocalfile, addurl, version, auth
  - 2: server_stats, translate, retry, cancel_pp, switch, change_cat, change_script, change_opts, fullstatus, get_files, move_nzf_bulk, pause, resume, warnings, scriptlog, get_cats, get_scripts, disconnect, watched_now, resume_pp, pause_pp, rss_now, nzbsearch&name=caps, retry_all, queue (all names), history (all names), status (all names), config&name=(empty, speedlimit, set_pause)
  - 3: get_config, set_config, set_config_default, del_config, shutdown, showlog, sessions (all), restart, restart_repair, gc_stats, eval_sort, nzbsearch (no name), browse, reset_quota, test_email, test_windows, test_notif, test_osd, test_pushover, test_pushbullet, test_apprise, test_prowl, test_nscript, config&name=(set_apikey, set_nzbkey, regenerate_certs, test_server, test_indexer, create_backup, purge_log_files)
  - 4: unknown mode (undefined)
- `config_locked` calls (return `{"status":false,"error":"Configuration locked"}` when `misc.config_lock` true, A:179): set_config, set_config_default, del_config, and every `mode=config` entry (including empty name).

### 1.3 Key check (`check_apikey`, I:244-302), in order
1. Resolve call -> `req_access`. `check_access` fail -> 403 as above.
2. `mode in ("version","auth")`: allowed with no key at all.
3. Session cookie (`sabnzbd_user`) valid (or login bypassed) AND header `X-CSRF-Token`-style token matches (header only) -> allowed. (CSRF header name constant `CSRF_HEADER` in S; third-party clients never use this.)
4. `apikey` param present: if `req_access == 1` and equals `nzb_key` -> allowed; elif equals `api_key` -> allowed (constant-time compare). Else 403 body `API Key Incorrect`.
   - So nzbkey is valid ONLY for level-1 calls (addfile, addlocalfile, addurl; version/auth need no key). nzbkey on `queue` -> 403 `API Key Incorrect` (T3:223).
   - api_key is valid for all levels.
5. No apikey but cookie/CSRF-token present: 401 `Session expired, reload the page` (stale token) or 403 `Access denied - Missing or invalid session token, reload the page and try again`.
6. Otherwise 403 body `API Key Required`.
- 403 bodies are `text/plain` and are EMPTY string when `misc.api_warnings` is false (default true) (I:466-468). Bad key also logs a WARNING (shown in `mode=warnings`: text contains "API Key Incorrect, Use the api key from Config->General in your 3rd party program:" - T1:339-353 asserts `_MSG_APIKEY_INCORRECT.lower()` in last warning text; the missing-key message is "API Key missing, please enter the api key from Config->General into your 3rd party program:").
- Messages (I:137-142): `API Key Required`, `API Key Incorrect`. Hostname check (global middleware, I:2329): if no username+password configured, Host header must be localhost, IPv4, bracketed IPv6, in `host_whitelist`, or end in `.local`/`.local.`; else 403 `Access denied - Hostname verification failed: https://sabnzbd.org/hostname-check` (empty body if api_warnings off). Port is stripped. Missing/empty Host -> refused.
- `mode=auth&key=K` (A:888): no key -> `auth="apikey"`; key==nzb_key -> `"nzbkey"`; key==api_key -> `"apikey"` (checked after, wins); else `"badkey"`. Response `{"auth":"apikey"}`.
- Config `username/password` only guards web UI pages; `/api` always requires key (or cookie+CSRF). `inet_exposure==5` + login: external hits /login for pages only.

### 1.4 Response headers (A:1363-1370)
Every `report()` response (JSON or XML): `Cache-Control: no-store`, `Pragma: no-cache`, `Access-Control-Allow-Origin: *`, `Content-Length`. Content-Type: `application/json; charset=utf-8` or `text/xml; charset=utf-8`  (Starlette appends charset for text/*; TV asserts `charset=(UTF|utf)-8`). No CORS preflight/OPTIONS handler (only GET/POST routes; OPTIONS -> 405). Optional `X-Frame-Options: SAMEORIGIN` when `x_frame_options` set. GZip middleware for bodies >= 1000 bytes (level 2) when client sends Accept-Encoding. 403/401 responses are text/plain without the CORS header.
- HTTP status: all handler results (including `{"status":false,"error":...}`) are HTTP 200. Non-200: 401/403 from auth only; 405 for other methods.
- Non-report responses: `showlog` (A:843, streaming `application/x-download;charset=utf-8`, `Content-Disposition: attachment;filename="sabnzbd.log"`, `Cache-Control: no-store`), `scriptlog` (`text/plain`, body = decompressed script log or empty; missing value -> JSON error).

## 2. report() and output formats (A:1322-1371)

`report(kwargs, error=None, keyword="value", data=None)`:
- `output=xml` -> XML; anything else (json, empty, text, whatever) -> JSON. Format check `_MSG_OUTPUT_FORMAT` is unused.
- JSON:
  - `error` truthy -> `{"status": false, "error": "<msg>"}`
  - `data is None` -> `{"status": true}`
  - else if `data` has `__iter__` AND `keyword` is falsy ("") -> the data itself IS the top-level JSON (dict or list; note `str` has `__iter__`, so a str with keyword="" would be emitted bare, none used)
  - else `{<keyword>: data}`. Default keyword is `"value"`.
  - `data=False` is NOT None -> e.g. history unchanged `{"history": false}`; `data=0` -> `{"position":0}`.
- XML:
  - keyword "" -> forced to `"result"`
  - error: `<result><status>False</status><error>msg</error></result>`
  - data None: `<result><status>True</status></result>`
  - else XmlOutputFactory.run(keyword, data)
  - Document = `<?xml version="1.0" encoding="UTF-8" ?>\n` + body + `\n`.
- JSON encoder is orjson/ujson/json: compact, UTF-8, ints/bools/null native.

### 2.1 XML rules (XmlOutputFactory, A:1374-1426)
- Scalars (`str,int,float,bool,None`): `<key>escaped</key>\n` where text = `xml.sax.saxutils.escape(str(v))` (only `& < >` escaped; no quote escape); `None` -> empty string `<key></key>`; `True` -> `True`, `False` -> `False`, floats via Python `str()`. Everything is text in XML, no type info.
- dict: `<key>` + children (each `run(childkey, value)`) + `</key>\n`. Empty-keyword dict emits nothing.
- list under tag K: `<K>` + items + `</K>\n`. Item element name: if element is dict -> `plural_to_single(K,"slot")`; list -> `plural_to_single(K,"list")`; tuple -> `"tuple"` default; scalar -> `plural_to_single(K,"item")` with text escaped. `_PLURAL_TO_SINGLE` (A:2268): categories->category, servers->server, rss->feed, indexers->indexer, scripts->script, warnings->warning, files->file, jobs->job; everything else uses default (`slot` for dicts, `item` for scalars, `list` for nested lists). Empty list: `<K></K>\n`.
  - queue slots: `<slots><slot>...</slot></slots>`; history `<slots><slot>`; get_files `<files><file>`; get_cats `<categories><category>Default</category>...`; get_scripts `<scripts><script>None</script>`; warnings `<warnings><warning>..`; browse `<paths><slot>..`; `nzo_ids` `<nzo_ids><item>id</item></nzo_ids>`; `stage_log` `<stage_log><slot><name/><actions><item>..</item></actions></slot></stage_log>`; `labels` `<labels><item>..</item></labels>`; config servers `<servers><server>..`; categories `<categories><category>`; sorters `<sorters><slot>`; rss `<rss><feed>`.
- Top-level XML for common responses: queue -> `<queue>...</queue>`; history -> `<history>`; version -> `<version>X</version>`; status flag -> `<result><status>True</status></result>`; addurl -> keyword "" -> `<result><status>True</status><nzo_ids><item>SABnzbd_nzo_x</item></nzo_ids></result>`; server_stats -> `<result><total>..</total><month>..<servers>..</servers></result>`; config -> `<config>`; fullstatus `<status>`; get_files `<files>`.
- TV-verified XML example (empty queue, `output=xml`):
```
<?xml version="1.0" encoding="UTF-8" ?>
<queue><version>4.x</version>
<paused>False</paused>
...
<sizeleft>0 B</sizeleft>
<size>0 B</size>
<noofslots_total>0</noofslots_total>
<status>Idle</status>
<timeleft>0:00:00</timeleft>
<noofslots>0</noofslots>
<start>0</start>
<limit>0</limit>
<finish>0</finish>
<slots></slots>
</queue>
```
(`<speed>0 </speed>` in TV is a whitespace-normalised `0`; real value is `to_units(0)` = `"0"`. `finishaction` None -> `<finishaction></finishaction>`.)

## 3. Value formatting (all numerics in queue/status are strings unless noted)

- `to_units(val, postfix="")` (M:631-683): non-number -> `""`. Unit tags `("", "K","M","G","T","P")`, base 1024. `<1024` -> n=0 no decimals. n>=2 -> 1 decimal; n<=1 -> 0 decimals. Value rounded to displayed precision first; if rounding reaches 1024 it bumps to next unit. Format `f"{sign}{val:.{dec}f} {unit}{postfix}"`; if n==0 and postfix=="" it's just the number with no unit. Negative -> leading `-`. Examples: `to_units(0,"B")="0 B"`, `to_units(0)="0"`, `to_units(1536,"B")="2 KB"` (round-half-even: Python `round(1.5,0)=2.0`), `to_units(1.2*GiB,"B")="1.2 GB"`, speed `to_units(bps)` -> `"512 K"`, `"1.5 M"`, `"0"`.
- `mb`, `mbleft`, `mbmissing` = `"%.2f" % (bytes / 1048576)`; `kbpersec` = `"%.2f" % (bps/1024)`; diskspace1/2/total = `"%.2f"` GiB (float formatted as string, e.g. `"123.45"`).
- `timeleft` = `calc_timeleft(bytes_left, bps)` (A:2250): `bytes_left<=0 or bps<=0` -> `"0:00:00"`; else `format_time_left(int(bytesleft/bps))` (M:145): `H:MM:SS` (hours not zero-padded), with days `D:HH:MM:SS`; `<=0 s` -> `"0:00:00"`. e.g. `"0:05:12"`, `"1:02:03:04"`.
- `avg_age`: `"-"` if avg_date year < 2000 else `calc_age` -> `"{days}d"` if >=1 day, else `"{hours}h"` if >=3600s, else `"{minutes}m"` (integer truncation; `"-"` on error).
- `percentage` = `str(int(((mb-mbleft)/mb)*100))` if `mb != mbleft` else `"0"` (string integer, 0-100; truncation; mbleft/mb are floats, not the formatted strings).
- `speedlimit` = `str(Downloader.bandwidth_perc)` (percent, `"0"` if unset); `speedlimit_abs` = `str(bandwidth_limit)` bytes/s (`"0"` unset; may be empty in some states per TV comment).
- `have_warnings` = `str(count)`; `cache_art` = `str(article_sum)`; `cache_size` = `to_units(size,"B")`; `quota`, `left_quota` = `to_units(...,"B")`; `have_quota` bool.
- `pause_int`: string, `"0"` when no timed pause, otherwise `"M:SS"` remaining (with `-` prefix if negative) (scheduler.py pause_int).
- `paused`, `paused_all`, `have_quota` are real JSON booleans. `noofslots*`, `start`, `limit`, `finish`, `index`, `time_added`, `direct_unpack` (see below) numeric types as given below.
- `finishaction`: `sabnzbd.QUEUECOMPLETE`, string (`shutdown_pc|hibernate_pc|standby_pc|shutdown_program`, or script name) or `null`.
- Status strings (`Status`, C:158-175): `Idle, Completed, Checking, Downloading, Extracting, Failed, Fetching, Grabbing, Moving, Paused, Queued, QuickCheck, Repairing, Running, Verifying, Deleted, Propagating`.
- Priority: constants `REPAIR_PRIORITY=3, FORCE_PRIORITY=2, HIGH_PRIORITY=1, NORMAL_PRIORITY=0, LOW_PRIORITY=-1, DEFAULT_PRIORITY=-100, PAUSED_PRIORITY=-2, STOP_PRIORITY=-4` (C:111-118). Queue slot `priority` is the NAME string via `INTERFACE_PRIORITIES.get(prio, NORMAL_PRIORITY)`: `2:"Force", 3:"Repair", 1:"High", 0:"Normal", -100:"Normal", -1:"Low"`. Any other priority (e.g. -2, -4) yields the int `0` (since default arg is NORMAL_PRIORITY=0, an int!) in the slot. Inputs (queue&name=priority, addurl/addfile `priority`, change_cat) take ints: `-100` default(cat), `-1` low, `0` normal, `1` high, `2` force, `-2` paused, `-4` stop (send to post-processing; returns no position -> `position: null`... `__set_priority` returns None for STOP so data is None only if that was last: `report(keyword="position", data=None)` -> `{"status":true}`).
- pp: `PP_LOOKUP = {0:"",1:"R",2:"U",3:"D"}`. Queue slot `unpackopts` = `str(opts_to_pp(repair,unpack,delete))` -> `"0".."3"`. History `pp` = letter `""|"R"|"U"|"D"`. Inputs `pp` / change_opts `value2` accept `0..3`; `change_opts` requires `value2.isdigit()` (so `-1` and letters -> `{"status":false,"error":"item does not exist"}`); note it does not validate range 0..3 beyond isdigit. In add* calls pp invalid/""/"-1"/"none" -> category default.
- cat/script display: `cat` slot = `nzo.cat or "None"`; categories "Default" in queue appears as `"*"` internally (`get_cats` returns `"*"`). `script` slot = script name or `"None"`. History `category` is the raw stored value (`"*"` for default). Filter `cat=Default` maps to `*` in history.

## 4. Modes (exhaustive)

Notation: `P(x)` = query/form param; "ok" = `{"status":true}`; "err(msg)" = `{"status":false,"error":msg}`. Error message constants (A:136-145): `expects one parameter`, `expects two parameters`, `expects integer value`, `item does not exist`, `not implemented`, `no file given`, `file does not exist`, `Format not supported`(unused), `Config item does not exist`, `Configuration locked`.

### 4.1 Queue
**`mode=queue`** (no/unknown name) -> `{"queue": {...}}` (A:341). Params: `start` int(0), `limit` int(0 = unlimited), `search` (case-insensitive substring of final name), `cat` or `category` (comma list; Default must be given as `*`? queue compares `nzo.cat in categories`, so use stored value e.g. `*`), `priority` (comma list of ints), `status` (comma list of status names; `Propagating` special), `nzo_ids` (comma list). Unknown `name` (e.g. `name=woooooops`) returns the normal queue (T1:515).
Queue object (field order as built; JSON key order = insertion): from `build_header(for_template=False)` then added:
```
version            str   "4.x.y"
paused             bool  Downloader.paused or paused_for_postproc
pause_int          str   "0" or "M:SS"
paused_all         bool
diskspace1         str   "%.2f" GiB free download dir
diskspace2         str   "%.2f" GiB free complete dir
diskspace1_norm    str   to_units(free*GiB)   e.g. "120.5 G"
diskspace2_norm    str
diskspacetotal1    str   "%.2f" GiB
diskspacetotal2    str
speedlimit         str   percent
speedlimit_abs     str   bytes/s
have_warnings      str
finishaction       str|null
quota              str   to_units(quota,"B")
have_quota         bool
left_quota         str
cache_art          str
cache_size         str   "0 B"
kbpersec           str   "%.2f"
speed              str   to_units(bps)  "1.5 M"
mbleft             str   "%.2f"  (non-paused/non-checking items only, plus forced)
mb                 str   "%.2f"
sizeleft           str   to_units(left,"B")
size               str
noofslots_total    int   count of non-paused (or Force) jobs
status             str   "Paused" | "Downloading"(bps>0) | "Idle"
timeleft           str   "0:00:00"
noofslots          int   jobs matching filters (len(all) when no search/nzo_ids)
start              int
limit              int
finish             int   start+limit
slots              [ ... ]
```
Order check vs TV: `noofslots_total, status, timeleft, noofslots, start, limit, finish, slots` (TV api_queue_empty XML shows `status` before `timeleft` before `noofslots`).
Slot (A:1812-1867):
```
index        int   position (start-based)
nzo_id       str   "SABnzbd_nzo_xxxxxxxx"
unpackopts   str   "0".."3"
priority     str   "Force"|"Repair"|"High"|"Normal"|"Low" (int 0 for odd values)
script       str   "None" or name
filename     str   final_name (job name)
labels       []    list of strings e.g. ["DUPLICATE","ENCRYPTED"] (nzo.labels)
password     str   "" if none
cat          str   "None" or category ("*" for default)
mbleft       str   "%.2f"
mb           str
size         str   to_units(bytes,"B")  "1.2 GB"
sizeleft     str
percentage   str   "0".."100"
mbmissing    str   "%.2f"
direct_unpack str|null  progress text if active, else null
status       str   see below
timeleft     str   "0:00:00" if paused/propagating/not downloading; else cumulative
avg_age      str   "3d" | "5h" | "10m" | "-"
time_added   int   unix timestamp
```
Slot `status`: if Downloader not paused and nzo.status not in (Paused, Fetching, Grabbing): `Propagating` if propagation_delay_left, `Checking` if checking, else `Downloading`. Otherwise nzo.status itself (`Paused`, `Fetching`, `Grabbing`, `Queued`...), with `Deleted` or Force priority forced to `Downloading`. Note: when queue is globally paused, slots show `Queued`/`Paused` raw status (TV with paused queue expects "Paused" via test setup). Slot timeleft: `"0:00:00"` if queue paused/paused_for_postproc/propagating/status not in (Downloading,Fetching,Queued) unless Force; else `calc_timeleft(running_bytes, bps)` where running_bytes accumulates `nzo.remaining` across preceding items on page (plus bytes of earlier pages).
Empty queue (TV api_queue_empty): `status:"Idle", sizeleft:"0 B", size:"0 B", noofslots_total:0, noofslots:0, start:0, limit:0, finish:0, slots:[], finishaction:null`.
Sonarr/Radarr rely on: `queue.slots[].{nzo_id,filename,cat,status,priority,mb,mbleft,timeleft,percentage}`, `queue.paused`, `queue.kbpersec`, `queue.speed`, `queue.diskspace1/2`.

**`mode=queue&name=delete&value=<ids>`** (A:248): `value=all` -> removes all (optional `search` filter): `{"status":bool(removed),"nzo_ids":[ids]}` (keyword "" so dict is top-level). Else comma list `value`; `del_files=1` deletes data (bool_conv). Empty value -> err("expects one parameter"). Response: `{"status": true, "nzo_ids": ["SABnzbd_nzo_a"]}`; `status` false and `nzo_ids: []` when nothing removed.
**`name=delete_nzf`** `value`=nzo_id, `value2`=comma nzf_ids -> `{"status":true,"nzf_ids":[...removed]}`; nothing removed -> `{"status":false,"nzf_ids":[]}`; missing -> err("expects two parameters").
**`name=rename`** `value`=nzo_id, `value2`=new name (a `{{password}}`/`password=` suffix is parsed out by set_final_name_and_scan_password unless `value3` given), `value3`=password -> `{"status": true|false}` (false if unknown nzo_id); missing value/value2 -> err("expects two parameters").
**`name=change_complete_action`** `value` in `shutdown_pc|hibernate_pc|standby_pc|shutdown_program`, anything else (including "" or scripts) clears it -> ok always (T1:640).
**`name=purge`** optional `search` -> `{"status":bool,"nzo_ids":[...]}` (removes everything / matching).
**`name=pause`** / **`name=resume`** `value`=comma nzo_ids -> `{"status":bool(handled),"nzo_ids":[ids]}` (ids echoed even if unknown; status false only if none given).
**`name=priority`** `value`=nzo_id(s), `value2`=int -> `{"position": <int>}` (new queue position; -1 on unknown id). Non-int value2 -> err("expects integer value"); missing -> err("expects two parameters").
**`name=sort`** `sort` in `name|size|bytes|avg_age|remaining|remaining_bytes` (case-insens), `dir` `asc|desc` -> ok; missing sort -> err("expects two parameters"). Unknown field silently no-op but returns ok. avg_age flips direction internally.

### 4.2 History
**`mode=history`** (A:615): `start`, `limit` (default `history_limit`=10 if 0/missing), `search`, `cat`/`category` (comma), `status` (comma, e.g. `Failed,Completed`), `failed_only=1` (forces status Failed), `nzo_ids` (comma), `archive=1` (show archived items instead), `last_history_update` int: if equal to server's counter returns `{"history": false}`.
```
{"history": {
  "total_size":"1.2 T", "month_size":"..", "week_size":"..", "day_size":"..",   // to_units(sum) no postfix, e.g. "1.2 G"
  "slots":[ {history slot} ],
  "ppslots": int,        // number of items currently in post-processing queue (matching)
  "noofslots": int,      // total matching items (db total + postproc)
  "last_history_update": int,
  "version":"4.x.y"}}
```
Key order: total_size, month_size, week_size, day_size, slots, ppslots, noofslots, last_history_update, version (TV XML order: `...<slots/>...<noofslots><ppslots><last_history_update><version>` per TV api_history_format: noofslots, ppslots, last_history_update, version; but code assigns `slots, ppslots, noofslots` in one tuple assignment, so insertion order is slots, ppslots, noofslots. Clients must not rely on order).
History slot (DB fetch, database.py:492 + unpack_history_info, and `add_active_history` A:2211 for PP items must have the same keys):
```
completed       int   unix time
name            str   job name
nzb_name        str   original nzb filename
category        str   "*" for default
pp              str   "" | "R" | "U" | "D"
script          str
report          str   "" or "future"(failed url fetch)
url             str
status          str   "Completed"|"Failed"|"Queued"|"Verifying"|"Repairing"|"Extracting"|"Moving"|"Running"|"QuickCheck"... 
nzo_id          str
storage         str   final folder path ("" until done)
path            str   incomplete (download) folder
script_line     str
download_time   int   seconds
postproc_time   int   seconds
stage_log       [ {"name":"Download","actions":["..."]} ]  sorted by stage order RSS,Source,Download,Servers,Repair,Filejoin,Unpack,Deobfuscate,Script
downloaded      int   bytes downloaded
fail_message    str
url_info        str
bytes           int   total size bytes
md5sum          str
password        str
duplicate_key   str|null
archive         bool
time_added      int
size            str   to_units(bytes,"B")  "1.2 GB"
action_line     str   "" unless in post-processing (e.g. "Unpacking 3/5")
loaded          bool  true only if PP is active on it
retry           bool  failed with existing incomplete folder, or report=="future"
```
Sonarr/Radarr use: `name, nzo_id, status, category, storage, bytes, fail_message, download_time`. `storage` is the complete-dir path of the job.
Searching: SQL `name LIKE ?` with `convert_search(search)` (substring), ORDER BY completed DESC.
**`name=delete`** `value` = nzo_id(s) comma | `all` | `failed` | `completed`; `search`; `archive=0` hard-deletes (else archive; `disable_archive` forces hard delete); `del_files=1`. -> ok. Empty value -> err("expects one parameter"). Unknown ids still ok. Jobs in PP are deleted permanently.
**`name=mark_as_completed`** `value`=ids -> ok; empty -> err("expects one parameter").

### 4.3 Status / orphan
**`mode=fullstatus`** and **`mode=status`** (no name) -> `{"status": {...}}` (A:493, 1663). Params `calculate_performance=1`, `skip_dashboard=1`. Object = build_header(trans_functions=False) fields (version, paused, pause_int, paused_all, diskspace1.., speedlimit, speedlimit_abs, have_warnings, finishaction, quota, have_quota, left_quota, cache_art, cache_size) PLUS: `logfile, weblogfile, webdir, loglevel (str), folders [orphan paths], configfn, warnings [warning objs], uptime, color_scheme, confighelpuri, pid, active_lang, rtl, my_lcldata, my_home, url_base, windows, macos, power_options, pp_pause_event, new_release, new_rel_url, cache_buster, delayed_assembler, loadavg, pystone, downloaddir, downloaddirspeed, completedir, completedirspeed, internetbandwidth`, (unless skip_dashboard) `active_socks5_proxy, localipv4, publicipv4, ipv6, dnslookup`, and `servers: [ {servername, serveractive, serveractiveconn, servertotalconn, serverconnections:[{thrdnum,art_name,nzf_name,nzo_name}], serverssl, serversslinfo, serveripaddress|null, servercanonname|null, serverwarning, servererror, serverpriority, serveroptional, serverbps(str units)} ]`. (`header["T"]` etc. functions are excluded: trans_functions False.)
**`mode=status&name=unblock_server&value=<server id>`** -> ok. **`delete_orphan`** `value`=folder name under download_dir (path traversal check; inside dir only) -> ok else err("item does not exist"). **`delete_all_orphan`**, **`add_all_orphan`** -> ok. **`add_orphan`** `value` -> ok / err("item does not exist").

### 4.4 Adding jobs (level 1: nzbkey accepted)
Common optional params: `pp`, `script`, `cat`, `priority`, `nzbname`, `password`. Sanitizing (M:240): cat ""/"none" -> None; pp ""/"-1"/"none"/invalid -> None; script ""/"default" -> None. `{{Cat}}` prefix in file name sets cat when none given.
Return shape for all three (keyword ""): `{"status": <res is "OK">, "nzo_ids": ["SABnzbd_nzo_xxxx", ...]}` (list; archives may add several; duplicates sent to history also return an id). Failure keeps `status:false` with `nzo_ids:[]` (HTTP 200, no `error` field).
- **`mode=addurl`** (A:701): `name`=URL (must start with `http`, else status false). `nzbname`, `password`. Missing name -> err("expects one parameter"). Returns immediately; job is a placeholder with status `Grabbing`.
- **`mode=addfile`** (A:375): multipart file in `name` or `nzbfile`; also accepts `pp, script, cat, priority, nzbname, password`. Accepts .nzb, .gz, .bz2, .zip, .rar, .7z (archives containing NZBs). Missing file -> err("expects one parameter") (T2:200: "No file provided, but key was accepted").
- **`mode=addlocalfile`** (A:418): `name`=server-side path. Missing -> err("expects one parameter"); not exist -> err("file does not exist"); wrong extension (not in .zip .rar .7z .nzb .gz .bz2) -> err("no file given"). `keep=True` (file not deleted).
- Response with `output=xml`: `<result><status>True</status><nzo_ids><item>SABnzbd_nzo_x</item></nzo_ids></result>`.

### 4.5 Job ops (level 2)
- **`mode=retry`** (A:396): `value`=nzo_id (history), optional new NZB upload in `name`/`nzbfile`, `password` -> `{"status":true,"nzo_id":"SABnzbd_nzo_new"}` else err("item does not exist"). (Singular `nzo_id`.) Failed URL-fetch history entries re-fetch the URL.
- **`mode=retry_all`**: `{"status": [nzo_id|null, ...]}` (keyword "status" with list data; items null where a retry failed). XML `<status><item>..</item></status>`.
- **`mode=cancel_pp`** `value`=nzo_ids -> `{"status":true,"nzo_ids":[..]}` else err("item does not exist").
- **`mode=switch`** `value`=nzo_id, `value2`=nzo_id OR integer queue index -> `{"result":{"position":<int>,"priority":<int>}}`; unknown ids `{"position":-1,"priority":0}`; missing -> err("expects two parameters"). Priority is the int (not name).
- **`mode=change_cat`** `value`=nzo_id(s), `value2`=category ("None"/"" treated as none -> default via cat_to_opts; empty string for value2 => err) -> `{"status": bool(changed>0)}`; missing -> err("expects one parameter"). (`status` JSON key here comes from keyword="status", data=bool.) Also re-applies the category's pp/script/priority.
- **`mode=change_script`** `value`, `value2`=script filename or "None" -> `{"status":bool}`; invalid script -> `{"status":false}` (no error key; T1:829); missing values -> err("expects one parameter").
- **`mode=change_opts`** `value`, `value2`=pp digit -> `{"status":bool}`; else err("item does not exist").
- **`mode=get_files`** `value`=nzo_id -> `{"files":[ {filename, mbleft:"%.2f", mb:"%.2f", bytes:"%.2f", age:"3d", nzf_id:"SABnzbd_nzf_xxx", status:"finished"|"active"|"queued", (set: str only for extrapars)} ]}`; unknown id -> `{"files":[]}`; missing value -> err("expects one parameter"). Note `bytes` is a STRING with 2 decimals.
- **`mode=move_nzf_bulk`** `name`=top|up|down|bottom, `value`=nzo_id, `nzf_ids`=comma, `size` (required int for up/down) -> `{"status":true,"nzf_ids":[..]}`; otherwise err("expects one parameter") (T1:1048 status false).

### 4.6 Global control
- **`mode=pause`**: ok (also cancels any scheduled resume). **`mode=resume`**: ok. There is NO duration param on `pause`; timed pause = `mode=config&name=set_pause&value=<minutes>` -> ok (minutes int; 0 resumes; >0 pauses and plans resume; `int_conv`).
- **`mode=pause_pp`** / **`resume_pp`** / **`watched_now`** / **`rss_now`** / **`disconnect`** / **`reset_quota`** -> ok.
- **`mode=shutdown`** (level 3): persists then replies ok (async), then process exits. **`mode=restart`**, **`mode=restart_repair`** -> ok then restart (listening sockets closed before reply).
- **`mode=config&name=speedlimit&value=<v>`**: `v` percent (`50`, `50%`; any bare number 1-100 is percent) or absolute (`500K`, `2M`, `1048576`); empty/`0` -> no limit (`bandwidth_perc` reset to cfg default) -> ok. Then `queue.speedlimit` (percent str) and `queue.speedlimit_abs` (bytes str) reflect it. Percent needs `bandwidth_max` set else no effect.
- **`mode=warnings`**: no name or `name=show` -> `{"warnings":[{"type":"WARNING","text":"...","time":1700000000,"origin":"interface123"}]}` (type = log level name `WARNING`/`ERROR`/`CRITICAL`; max 20 stored); `name=clear` -> ok (clear returns None, so `{"status":true}`); other name -> err("not implemented").

### 4.7 Info
- **`mode=version`** -> `{"version":"4.x.y"}` (no key needed).
- **`mode=auth`** -> `{"auth":"apikey"|"nzbkey"|"badkey"}`.
- **`mode=get_cats`** -> `{"categories":["*","movies","tv"]}` ("*" first for default, then by `order`). **`mode=get_scripts`** -> `{"scripts":["None","script.py",...]}` ("None" first, case-insensitive sort).
- **`mode=server_stats`** -> (keyword "") top-level `{"total":<int bytes>,"month":..,"week":..,"day":..,"servers":{"<server name>":{"total":int,"month":int,"week":int,"day":int,"daily":{"YYYY-MM-DD":bytes},"articles_tried":{"YYYY-MM-DD":int},"articles_failed":{..}}}}`. XML: `<result><total>..</total>...<servers><name>...` (server names used as tags).
- **`mode=translate`** `value`=acronym -> `{"value":"<translated or same>"}`; empty value -> translation-file stats.
- **`mode=gc_stats`** -> `{"value":[str,...]}` (keyword default "value", data list of TryList reprs).
- **`mode=eval_sort`** `sort_string, job_name, multipart_label` -> `{"result":"<path>"}`; missing sort_string/job_name -> err("not implemented").
- **`mode=browse`** `name`=path (folder), `compact=1`, `show_files=1`, `show_hidden_folders=1` -> `{"paths":[{"name":"dir","path":"/full/dir","dir":true},...]}` (first entry may be `{"current_path": ...}`/parent-dir entry per `pathbrowser`; folders first, sorted). `compact=1` -> `{"paths":["/path/a","/path/b"]}` listing the dirname of `name`.
- **`mode=showlog`**: log download (see 1.4). **`mode=scriptlog`** `value`=nzo_id. **`mode=sessions`** -> `{"sessions":[{"id":"16chars","created":int,"last_seen":int,"expires":int,"ip":"..","user_agent":".."}]}`; `name=delete&value=<id>` -> ok / err("item does not exist") / err("expects one parameter"); `name=delete_all` -> ok.
- **`mode=nzbsearch`** (`search`, `cat`) -> `{"nzbsearch":{"query":..,"results":[...asdict + "age"],"total":n,"total_available":n}}`; **`nzbsearch&name=caps`** -> `{"nzbsearch":{"categories":[..],"indexers":[..]}}`.

### 4.8 Config
- **`mode=get_config`** `section`, `keyword` (both optional) (A:200) -> `{"config":{...}}`:
  - no section: `{"config":{"misc":{...},"servers":[...],"categories":[...],"rss":[...],"sorters":[...],"indexers":[...],"logging":{..},...}}` (every section; passwords shown as ten asterisks `"**********"` via get_stars (config.py:423; empty password stays `""`); non-public options omitted).
  - section only: `{"config":{"<section>": {...}|[...]}}`; special sections (servers, rss, indexers, categories, sorters) are LISTS of dicts; others (misc, ...) are dicts keyword->value (values typed: ints/bools/strings/lists as stored).
  - section+keyword: scalar section `{"config":{"misc":{"complete_dir":"/x"}}}`; special section `{"config":{"servers":[{...single}]}}`. Unknown section/keyword -> `{"config":{}}` (T1:503).
  - Category dict: `{"name":"movies","order":1,"pp":"","script":"Default","dir":"movies","newzbin":"","priority":-100}` (default cat `name:"*"`, `priority` int, `newzbin` comma string).
  - Server dict: `name, displayname, host, port, timeout, username, password("**********"), connections, ssl, ssl_verify, ssl_ciphers, enable, required, optional, pipelining_requests, retention, expire_date, quota, usage_at_start, priority, notes`. Indexer: `name, host, api_key, api_path, enable, notes`. Sorter: `name, order, min_size, multipart_label, sort_string, sort_cats[], sort_type[int], is_active`. RSS: `name, uri, cat, pp, script, enable, priority, fetch_duplicates, filter0..N`.
  - Sonarr/Radarr read `config.misc.complete_dir`, `config.misc.history_retention`, `config.categories[].{name,dir}`.
- **`mode=set_config`** (A:206): `section`, `keyword` (or `name` for multi-item sections), `value` for plain options. Special sections (servers, rss, categories (name lowercased), sorters, indexers) take all item fields as params and create/update. Plain: unknown section/keyword -> err("Config item does not exist"). Success: saves ini, returns same shape as get_config for the item: `{"config":{"misc":{"language":"nl"}}}`; special: `{"config":{"sorters":[{...}]}}`. Protected options (`protect=True`, e.g. inet_exposure, local_ranges, api_warnings) silently ignore set. Passwords equal to all `*` are ignored. config_lock -> err("Configuration locked").
- **`mode=set_config_default`** `keyword` (repeatable; misc only) -> ok.
- **`mode=del_config`** `section` in {categories,rss,servers,sorters,indexers}, `keyword` -> ok (even if keyword unknown); other section -> err("not implemented").
- **`mode=config&name=set_apikey`** -> `{"apikey":"<32 hex chars>"}`; **`set_nzbkey`** -> `{"nzbkey":"<32>"}`. (Old key invalid immediately.)
- **`config&name=regenerate_certs`** -> `{"value": bool}`. **`create_backup`** -> `{"value":{"result":bool,"message":"<path>"}}`. **`purge_log_files`** -> ok.
- **`config&name=test_server`** (server-params `host, port, username, password, server, connections, timeout, ssl, ssl_verify, ssl_ciphers, pipelining_requests`) -> `{"value":{"result":true,"message":"Connection Successful!"}}`; failures `{"value":{"result":false,"message":"<reason>"}}` (messages: "The hostname is not set.", "There are no connections set. Please set at least one connection.", "Password masked in ******, please re-enter", "Invalid server details", "Server requires username and password.", "Timed out", "Could not determine connection result (%s)", or server's NNTP text).
- **`config&name=test_indexer`** (`indexer, host, api_key`) -> `{"value":{"result":bool,"message":"Connected"|err}}`.
- **`config` (no/unknown name)** -> err("not implemented").
- **Notification tests** `test_email, test_windows, test_notif, test_osd, test_prowl, test_pushover, test_pushbullet, test_apprise, test_nscript`: ok when the notifier returns empty/None; else err(<message>). For `test_email` success is the string "Email succeeded".
- Generic: unknown mode -> `{"status":false,"error":"not implemented"}` (T1:233).

## 5. Quick contract cheatsheet for Sonarr/Radarr/Prowlarr/nzb360/LunaSea
- Test connection: `GET /api?mode=version&output=json` (no key) then `mode=get_config` / `mode=queue&apikey=` for key validation (bad key -> HTTP 403 text `API Key Incorrect`).
- Add: `mode=addurl&name=<url>&nzbname=&cat=&priority=&pp=&apikey=` or multipart `mode=addfile` with file field `name` (Sonarr uses `name`; others `nzbfile`) -> `{"status":true,"nzo_ids":[...]}`.
- Queue: `mode=queue&start=0&limit=N`; remove: `mode=queue&name=delete&value=<nzo_id>&del_files=1`; history remove: `mode=history&name=delete&value=<nzo_id>&del_files=1`.
- Client state: queue.paused, queue.status, history.slots[].storage/status/fail_message.
- All booleans in JSON are real booleans; sizes/mb strings; counts/timestamps ints.

## 6. Known quirks to preserve
- `priority` slot returns int `0` (not "Normal") for priorities outside {3,2,1,0,-100,-1}.
- change_script/change_cat return `{"status":false}` without `error` on failure; change_opts and retry return error.
- `history` unchanged marker: `{"history": false}` (only when client passes `last_history_update`).
- XML status values are `True`/`False` (capitalised), None -> empty element.
- nzbkey works only for level-1 modes; wrong key logs a warning surfaced in `mode=warnings`.
- 401/403 responses are text/plain; empty body when `api_warnings=false`.
