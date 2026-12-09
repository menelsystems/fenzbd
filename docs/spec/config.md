# sabnzbd.ini compatibility spec

> Written in our own words from reading SABnzbd's behaviour. `file:line` references point into the
> SABnzbd source tree used for comparison and are kept for traceability only; no SABnzbd code is
> reproduced here, and fenzbd contains none.

Source: SABnzbd (Python) at `ref/sabnzbd/` (paths below relative to it). `cfg.py`=sabnzbd/cfg.py, `config.py`=sabnzbd/config.py, `const`=sabnzbd/constants.py. CONFIG_VERSION = 19 (const:21).
All claims cite file:line. Statements marked (configobj) come from the third-party `configobj` library (not in the ref tree) and are from knowledge of its source, not verifiable here.

## 1. File format

### 1.1 Library and encoding
- INI is parsed/written by `configobj.ConfigObj` (config.py:37, class `SABnzbdConfig(ConfigObj)` :772). Always UTF-8: `encoding="utf-8", default_encoding="utf-8"` (:790-791).
- Format = configobj INI: `key = value` lines, nested sections with repeated brackets: `[misc]`, `[[sub]]`. `#` comments. Top-level scalars come before first section.
- Top-level keys SABnzbd manages (plain keys, NOT special to configobj): `__version__ = 19` and `__encoding__ = utf-8`, set on every read (:869-870). Fresh file is created as `__version__=19\n[misc]\n[logging]\n` (:838). Real files therefore start `__version__ = 19\n__encoding__ = utf-8\n[misc]...` (test data tests/data/sabnzbd.basic.ini; test_functional_misc.py:54).
- Version check: if `int_conv(__version__) > 19` -> refuse to load ("Incorrect version number", :862-865). Missing/invalid version is ignored. Version is always rewritten to "19".
- Unknown keys, unknown sections and comments are preserved on rewrite, because the live ConfigObj is the file structure and save only overwrites known keys (:910-924). Rust implementation SHOULD round-trip unknown keys/sections/comments. Keys for options removed upstream (e.g. `par_option`) are only removed by explicit migration (:963).
- configobj write layout (configobj): all scalars of a section first, then its subsections; `key = value` with single spaces around `=`; subsections written as `[[name]]`; nested keys indented by `indent_type * depth`. indent_type is taken from the first indented line of the loaded file, else 4 spaces (configobj DEFAULT_INDENT_TYPE). Reading is indent-insensitive, so accept both.

### 1.2 Value encoding rules (configobj, list_values=True, stringify=True defaults)
Read:
- Unquoted value with a top-level comma => Python list (split on commas, each item stripped; items may be quoted). Trailing comma => list with one item (`a,` -> ["a"]); lone `,` -> empty list `[]`.
- Single (`'..'`) or double (`".."`) quoted value => string (commas inside stay literal). `"""` / `'''` => multiline strings.
- Empty unquoted `key =` => "" (empty string). `""` => "".
- Inline comment: `# ...` after an unquoted value is a comment; `#` inside quotes is literal.
- Everything is a string at parse time (no int/bool typing, no configspec): SABnzbd converts per option type (see 1.3).
Write (ConfigObj._quote):
- list -> `a, b, c` (", " separator); one element -> `a,`; empty -> `,`. List elements are quoted individually under the string rules below.
- str: empty -> `""`; quoted with `"..."` if it contains `,`, or starts/ends with whitespace/quote, or contains `#` (use `'...'` if it contains `"`); if it has both `'` and `"` -> triple-quote (`"""` unless value contains `"""`, then `'''`); newline -> triple-quote; both triple kinds -> write fails (ConfigObjError). Otherwise unquoted.
- int/float written via `str()` (floats e.g. `100.2`, `0.005`). Bools are NEVER written as True/False: OptionBool stores int 0/1 (config.py:201-222). So booleans in file are `0`/`1`.
- A str-typed option whose file value is an unquoted comma list is stored as a Python list and written back as a list (no coercion in `OptionStr.set`, :392-402; `strip` only applies to str). Be tolerant: Rust should accept a list for a string option (join with ", " when a string is needed) and round-trip it.

### 1.3 Reading per type (Option classes, config.py:58-443)
- `Option.get()` returns stored value, else default (:91-96). `set(None)` is ignored. Setting only marks config dirty if value differs from current/default (:120-128) (lists/dicts always mark dirty).
- bool (`OptionBool`, :201): stored via `bool_conv(v)=bool(int_conv(v))` (misc.py:1237) where `int_conv` = `int(v)` or 0 on error. => "1" true; "0", "", "true", "True", "yes", "on" all FALSE (only integers parse). Non-zero ints (e.g. "2") are true. Read back as int 0/1.
- number (`OptionNumber`, :155): int if the DEFAULT is a Python int, float if default is float. `int(value)`/`float(value)` conversion; ValueError -> default (so "1.5" for an int option -> default). Then clamped: `>maxval -> maxval`, `<minval -> minval` (:190-194). Note: clamping applies to the value set, the unset default is not clamped (e.g. `history_retention_number` default 0 with min 1). `OptionNumber` with a `validation=` skips clamping (none currently use it).
- str (`OptionStr`, :366): `.strip()` unless `strip=False` (only `movie_sort_extra`); optional validator returns `(error, value)`; `set(val)` is applied with validator's returned value even when error (None => `Option.set` ignores None, keeping previous value). Helper getters `get_int/get_float` accept K/M/G/T/P units (`from_units`, misc.py:606: regex `(\d+\.*\d*)\s*([KMGTP]?)`, case-insens, 1024-based, "-1" -> -1, non-matching -> 0).
- list (`OptionList`, :312): if file gave a list, used as is; if a string: if it has neither `"` nor `,` -> `value.split()` (WHITESPACE split); else regex `RE_PARAMFINDER = '.*?'|".*?"|[^'",\s][^,]*` findall (:55,335-338) (quotes are NOT stripped by this regex; items keep their surrounding quotes and trailing spaces are not stripped for the third alternative). Validator then runs on the list. API shows lists as ", ".join.
- dir (`OptionDir`, :225): string; `get()` normalises separators for platform (`/` -> `\` on Windows, `\` -> `/` elsewhere, :253-259). `set` strips; runs validator `(root, value, default) -> (error, value)`; creates dir if `create` flag; on error value NOT changed (:285-301).
- password (`OptionPassword`, :409): see 1.4.
- Reading procedure (:872-880): for every non-special section registered in the option DB, for each registered option present in the file call `option.set(file_value)` (validators/clamps apply; failures keep default). Missing keys keep their default; on the next save `save_config` writes ALL registered options (:920-924), so every known key appears in the file afterwards.
- Special sections (`servers`, `categories`, `rss`, `sorters`, `indexers`) are rebuilt from scratch from the file (:885-890): each `[[name]]` subsection becomes an object whose `set_dict` only reads the keys in `KEYWORDS` (unknown keys in a subsection are ignored on read but kept in the file structure).

### 1.4 Passwords ("encoded" helper, config.py:1368-1401)
- Prefix `!!!encoded!!!`. `encode_password(pw)` (:1371): builds prefix + for each char `"%2x" % ord(c)` (lowercase hex, SPACE-padded to width 2 for ord<16), but only RETURNS the encoded form if the password contains `#`, or any char with ord<33 or ord>126 (:1378). Otherwise returns plaintext.
- `decode_password(pw, name)` (:1386): if starts with prefix, read 2-char groups after the prefix, `chr(int(pair,16))` (space-padded pair parses fine); any ValueError -> log error, return "". Not prefixed -> returned unchanged. Bug to replicate/avoid: chars >255 encode to 3+ hex digits and decode incorrectly (pair-wise); chars 127-255 round-trip.
- IMPORTANT: when saving, the INI gets the DECODED password: `save_config` writes `option()` (:924) and `ConfigSection.get_dict` uses `attr()` (:521) and `OptionPassword.__call__ -> get() -> decode_password` (:415-417,441). So passwords are written PLAINTEXT (configobj quotes it if it contains `#`/`,`/etc.). The `!!!encoded!!!` form is only produced by `set()` in memory and is only read from older files. Rust: decode on read when prefixed; write plaintext (or, for safety, either is readable by SABnzbd since decode passes unprefixed values through).
- `OptionPassword.set`: ignored when value is None, or non-empty consisting only of `*` (masked placeholder) (:436-439). Empty string "" sets empty.
- API masking: `get_stars()` = 10 asterisks if non-empty else "" (:423-427).
- Password options: `misc.password`, `misc.email_pwd`, `servers.*.password`, `indexers.*.api_key`.

### 1.5 Section structure
```
__version__ = 19
__encoding__ = utf-8
[misc]            # flat options (most options), incl. email_*
[logging]         # log_level, max_log_size, log_backups
[ncenter] [acenter] [ntfosd] [prowl] [pushover] [pushbullet] [apprise] [nscript]   # notifications, flat
[servers]   [[<id>]]  ...   # ConfigServer
[categories][[<name>]] ...  # ConfigCat, always includes [[*]]
[rss]       [[<feed>]] ...  # ConfigRSS
[sorters]   [[<name>]] ...  # ConfigSorter
[indexers]  [[<name>]] ...  # ConfigIndexer (newznab search)
```
- Subsection names: `clean_section_name` = `name.strip("[]")`; empty after strip -> ValueError (:1358-1365). configobj quotes names with special chars. Duplicates handled via `unique_name`: `name@1`, `name@2`... (:475-484) (API create path only).
- Every subsection is written with an extra key `name = <section name>` FIRST (get_dict, :515) followed by KEYWORDS in declared order (:504-522, 918). On read `name` is ignored (section header is the identity).
- Sections are created in save order of option DB (import order of cfg.py then special sections). Order in file is irrelevant for reading; new sections appended after existing ones.
- Sorters: `sort_type` written as a list of ints, `sort_cats` list (:666-669). Categories: `newzbin` written as a ", "-joined STRING (:645-648) (configobj quotes it because it contains comma if >1 tag; tags like `TV > HD` contain no comma, written unquoted as `TV > HD`, read back as one string -> whitespace-split ... see validate_single_tag cfg.py:170, which re-joins `[a, ">", b]`).
- RSS: filters are NOT a single key; saved as keys `filter0`, `filter1`, ... each a 7-element list `[cat, pp, script, type, value, priority, enabled]` (config.py:709-714, 732-765, rss.py:492). Default single filter when none in file: `["", "", "", "A", "*", -100, "1"]` (:747). Filter type letters: A accept, M must-match, R reject, C category, `<` at-most size, `>` at-least size, F from, S from-show, G age (rss.py:86-100). On read, filters are taken from keys `filter0..filterN-1` (N = number of keys in the subsection incl. name); gaps stop nothing (loop checks each index up to key count) (:716-725). Note the filter value itself may contain commas -> written quoted by configobj.

### 1.6 Config file location (SABnzbd.py)
- `-f/--config-file <path>` (SABnzbd.py:205, 809, 899-901) `evaluate_inipath` (:662-678): normalise+abspath; if it's a directory -> `<dir>/sabnzbd.ini`; elif file (or file+".bak") exists -> as-is; else if basename has a dot at index>=1 -> as-is, else `<path>/sabnzbd.ini`.
- Default (`get_user_profile_paths`, SABnzbd.py:342-388), `DIR_LCLDATA` (dir of ini, holds admin/logs) and `DIR_HOME`:
  - Windows: `%LOCALAPPDATA%\sabnzbd\sabnzbd.ini` (SHGetFolderPath CSIDL_LOCAL_APPDATA, fallback `%AppData%` with `\Roaming`->`\Local`), HOME=`%USERPROFILE%`.
  - macOS: `$HOME/Library/Application Support/SABnzbd/sabnzbd.ini`, HOME=`$HOME`.
  - Linux/Unix: `$HOME/.sabnzbd/sabnzbd.ini`, HOME=`$HOME` (DEF_WORKDIR="sabnzbd", const:78).
  - Daemon mode: both = program dir (:344-348). No HOME -> panic.
- If ini is at a non-default location: `DIR_HOME = dirname(ini)` (:912-913). Always `DIR_LCLDATA = dirname(ini)` (:916). If neither ini nor ini.bak nor the folder exist, the folder is created (`makedirs`, :918-923).
- Process sets `umask(077)` unless already stricter (SABnzbd.py:266-267); new default ini created with umask 077 (config.py:835-840).

### 1.7 Backup + atomic-ish write (`save_config`, config.py:895-962)
- Skipped if not dirty and not forced (:898). Skipped (warning) if `misc.config_lock`=1 (:906). Error if no filename.
- Steps: (1) copy all option-DB values into the ConfigObj (:910-924); (2) `is_writable(file)` (owner-write bit; nonexistent = true); (3) `shutil.copyfile(file, file+".bak")` + `copymode` (:937-938) — backup is made BEFORE EVERY SAVE (single generation, overwritten); failure aborts save; (4) `ConfigObj.write()` directly to the file (NOT write-temp-then-rename: file is truncated and rewritten in place); (5) `copymode(bak, file)`; on exception remove file and rename `.bak` back (:952-960).
- Read fallback (:824-855): if file missing or `try_backup` -> copy `<file>.bak` over `<file>`; if still missing create default; if the file fails to parse -> retry once with `.bak`; if that fails too, error `"<path>" is not a valid configuration file`. Parse is validated on a throwaway ConfigObj before touching state.
- Fenzbd recommendation (compatible superset): write to temp + fsync + rename, still maintain `.bak` copy before writing.
- Config zip backup (`create_config_backup`, :964-1009): `sabnzbd_backup_<ver>_<YYYY.MM.DD_HH.MM.SS>.zip` in `backup_dir` (else `complete_dir`), containing `totals10.sab`, `history1.db` (from admin dir), `server.cert`/`server.key`/`server.chain` (HTTPS files, fixed names) and `sabnzbd.ini`. Restore (:1036-1085): ini written after `remove_protected_options` (strips options flagged `protect=True` in non-special sections: `inet_exposure, api_warnings, verify_xff_header, local_ranges, xff_trusted_hosts, email_dir`) then re-read and saved; other files copied into admin dir (also `rss_data.sab`); https_* settings repointed to restored basenames. `validate_config_backup` = zip contains `sabnzbd.ini`.

## 2. Path resolution and special behaviours

### 2.1 Directory options (`set_root_folders`, cfg.py:802-818)
Roots: `home` = DIR_HOME, `lcldata` = DIR_LCLDATA (dir of ini unless default location, where lcldata=default profile dir and home=user home).
| option | root | notes |
|---|---|---|
| download_dir | home | default `Downloads/incomplete` |
| complete_dir | home | default `Downloads/complete` |
| script_dir | home | not created, no writable check (writable=False) |
| email_dir | home | protect |
| backup_dir | home | |
| dirscan_dir | home | writable=False |
| password_file | home | create=False |
| nzb_backup_dir | lcldata | default "" |
| admin_dir | lcldata | default `admin` |
| log_dir | lcldata | default `logs`; empty -> default (validate_default_if_empty) |
| https_cert / https_key / https_chain | admin_dir path (`set_root_folders2`, :815-818, after config read) | defaults `server.cert`, `server.key`, chain "" ; create=False |
| category `dir` | complete_dir path | validate_category_dir; trailing `*` allowed |
- `real_path(loc, path)` (filesystem.py:387-420): strip; `~/` prefix expands to `$HOME` (non-Windows); relative => `join(loc, path)` normalised; absolute normalised. Windows: `/`->`\`, drive-letter/UNC handling, leading `\` takes drive from loc.
- Create-on-demand: `OptionDir.get_path()` returns absolute path and creates it if `create=True` and missing (:261-268). download_dir/complete_dir are `create=False` at definition (cfg.py:455,464) and switched to `set_create(True)` + `create_path()` in `initialize()` (__init__.py:249-252). `create_real_path` (filesystem.py:424-456): makedirs (applying `permissions` option as octal if `apply_permissions`), then verifies dir and (if writable=True) actual write test with `sab_test.txt`. `set()` on a dir option with create creates immediately; error -> value not changed.
- Dir validators: `validate_download_vs_complete_dir` (cfg.py:330) rejects dirs inside program dir, download==complete or complete inside download; `validate_safedir` for admin_dir/download_dir requires empty queues and warns on network paths; `validate_category_dir` (:319) rejects category dir equal to download dir or inside program dir; `validate_scriptdir_not_appdir` only warns. `validate_default_if_empty`: empty -> default.
- Category dir trailing `*` (postproc.py:785): job files are placed directly without a per-job subfolder.

### 2.2 api_key / nzb_key
- `create_api_key()` = `uuid.uuid4().hex` -> 32 lowercase hex chars (config.py:1404-1406). Defaults of `api_key` and `nzb_key` are generated at import time (cfg.py:443-444), i.e. a fresh random value per process when absent from the ini; first `save_config` writes them (all options are written). Regenerated via API `config&name=set_apikey|set_nzbkey` (api.py:1127-1137). Keys compared constant-time (interface.py:275-277).

### 2.3 Special/guard settings (flags in cfg.py)
- `protect=True` (not settable via API `set_config` nor via backup restore): see 1.7 list. `public=False` options are hidden in API output: `fixed_ports, direct_unpack_tested, sorters_converted, enable_tv_sorting, tv_sort_string, tv_categories, enable_movie_sorting, movie_sort_string, movie_sort_extra, movie_categories, enable_date_sorting, date_sort_string, date_categories` (:416-418, 533-544).
- `config_lock`=1 blocks saving entirely (:906) and API config calls.
- `fixed_ports`: set True after first successful port selection (SABnzbd.py:995); if ports busy and fixed -> abort instead of finding a free port; otherwise new free port saved into `port`/`https_port`.
- `https_port` empty string => same as `port` (SABnzbd.py:611-623).
- `OptionDir` platform: Windows paths normalised to backslashes.
- Callbacks/restart-required options (__init__.py:256-276): host, port, url_base, log_dir, https_*, enable_https, socks5_proxy_url need restart.
- `validate_script`: value invalid unless a real script in script_dir; "None"/empty becomes `"None"`; skipped before init (cfg.py:278-284). Category `script`: "Default" means use default category's script; "None" none (interface.ConvertSpecials, interface.py:1575).
- `validate_host` (web host): accepts IP literal, else must resolve (not plain integer); `validate_url_base`: ensure leading `/`, strip trailing `/`; `validate_color_scheme` (case-insens match to existing scheme name, else reject) ; `validate_permissions`: octal string, non-zero; `host_whitelist` lowercased; `validate_email` etc only when email enabled.

### 2.4 Migrations (`config_conversions`, cfg.py:889-975; tracked by `misc.config_conversion_version`, final value 6)
Run at `initialize()` (__init__.py:286), then `save_config()`.
1. `<1`: `auto_sort` "0"->"" and "1"->"avg_age asc"; if not `sorters_converted`: `convert_sorter_settings()` (misc.py:1890-1972) turns enabled legacy `enable_tv_sorting/date/movie` + `*_sort_string` + `*_categories` into `[sorters]` entries named "Series Sorting" (order 0, type [1], min_size=episode_rename_limit, sort_string, sort_cats, is_active), "Date Sorting" (type [2]), "Movie Sorting" (type [3], min_size=movie_rename_limit, multipart_label=movie_sort_extra); orders increment 0,1,2 over those enabled; GUESSIT_SORT_TYPES {0 all,1 tv,2 date,3 movie,4 unknown} (const:189); set `sorters_converted=1`. `no_series_dupes`->`no_smart_dupes` and reset to 0. `history_retention` (legacy string): if contains "d" -> option `days-delete`, number=int(str minus "d"); else n>0 -> `number-delete` number=n; n<0 -> `all-delete`; then history_retention cleared (misc.py:1975-1987). Empty `host_whitelist` -> hostname. Empty `cache_limit` -> `get_cache_limit()` (1/4 of RAM, max `1G`, min 32M else "500M" on Win/macOS or "" on Linux, misc.py:835-862). Version=1.
2. `<2`: no-op. 3. `<3`: no-op (par_option dropped).
4. `<4`: every server with `ssl_verify==2` -> 3.
5. `<5`: every EXISTING server gets `pipelining_requests=1` (new-server default is 2).
6. `<6`: pop `misc.par_option` (list joined by space); regexp `(?:^|\s)-t\s*(\d+)` -> `par2_threads`; `(?:^|\s)-T\s*(\d+)` -> `par2_file_threads`.
- Legacy keys remaining in code: `no_series_dupes`, `history_retention`, tv/movie/date sorting keys (kept registered only for conversion).

### 2.5 The "*" default category (config.py:1173-1193)
`get_categories()` guarantees `[[*]]`. If `*` missing from DB it creates: `*` {order 0, pp "3", script "None", priority 0 (NORMAL)}, then suggestions `movies`(order 1), `tv`(2), `audio`(3), `software`(4) with all other fields default, and force-saves the config. `get_category(cat)` falls back to `*` for unknown. Ordering: `*` first, then others sorted by `order`. API category names are lowercased (api.py:1481); names loaded from ini are used as-is.

### 2.6 Other behaviours
- Server `set_dict`: if `displayname` empty, set to section name (:604-605). `usage_at_start` reset to current usage when `quota` changes via WebUI (:600-601, API path only).
- RSS `get_rss()` repairs URI lists split on commas: an item without scheme following an item with scheme is re-appended to the previous with a comma (:1196-1219); feed `uri` validator strips and drops empty items, at least one required (cfg.py:189-193).
- `OptionList.set` with a string and no comma/quote splits on whitespace.
- `ssl_verify`: 0=No, 1=Minimal, 2=Medium(legacy), 3=Strict (:581).

## 3. Subsection schemas (key order as written after `name`)

### 3.1 `[servers]` -> `[[<id>]]` (ConfigServer, config.py:545-613; id is the section name and is the stats key; displayname defaults to id)
| key | type | default | constraints |
|---|---|---|---|
| name | str | (section name) | written, ignored on read |
| displayname | str | "" -> section name | |
| host | str | "" | lowercased+stripped (all_lowercase) |
| port | int | 119 | 0..65535 |
| timeout | int | 60 | 20..240 |
| username | str | "" | |
| password | password | "" | encoded helper |
| connections | int | 1 | 0..500 |
| ssl | bool | 0 | |
| ssl_verify | int | 3 | no clamp; 0..3 meaningful |
| ssl_ciphers | str | "" | |
| enable | bool | 1 | |
| required | bool | 0 | |
| optional | bool | 0 | |
| pipelining_requests | int | 2 (DEF_PIPELINING_REQUESTS const:130) | 1..20 |
| retention | int | 0 | days; none |
| expire_date | str | "" | |
| quota | str | "" | units string e.g. "100G" |
| usage_at_start | int | 0 | |
| priority | int | 0 | 0..99 |
| notes | str | "" | |
(`send_group` does NOT exist in this version.)

### 3.2 `[categories]` -> `[[<name>]]` (ConfigCat, :631-648)
| key | type | default | notes |
|---|---|---|---|
| name | str | | written |
| order | int | 0 | 0..100 |
| pp | str | "" | "" = use `*`'s; "0".."3" (0 none, 1 R, 2 U, 3 D; PP_LOOKUP const:151) |
| script | str | "Default" | "None"/script name |
| dir | dir | "" | relative to complete_dir; trailing `*`; validate_category_dir; create=False |
| newzbin | list | [] | indexer tags; validate_single_tag; written as joined string |
| priority | int | -100 (DEFAULT_PRIORITY) | -100 default, -4 stop, -2 paused, -1 low, 0 normal, 1 high, 2 force, 3 repair (const:142-149) |
`*` defaults: order 0, pp "3", script "None", priority 0.

### 3.3 `[rss]` -> `[[<feed>]]` (ConfigRSS, :732-765)
| key | type | default | notes |
|---|---|---|---|
| name | str | | written |
| uri | list | [] | validator: strip, drop empties, >=1 required else error (value unchanged) |
| cat | str | "" | |
| pp | str | "" | |
| script | str | "" | |
| enable | bool | 0 | |
| priority | int | -100 | min -100 max 2 |
| fetch_duplicates | bool | 0 | |
| filter0..filterN | list(7) | `["","","","A","*",-100,"1"]` if none | cat,pp,script,type,value,priority,enabled |

### 3.4 `[sorters]` -> `[[<name>]]` (ConfigSorter, :651-669)
| key | type | default | notes |
|---|---|---|---|
| name | str | | written |
| order | int | number of existing sorters at creation | 0..100 |
| min_size | str | "50M" (DEF_SORTER_RENAME_SIZE const:92) | units |
| multipart_label | str | "" | |
| sort_string | str | "" | |
| sort_cats | list | [] | |
| sort_type | list of int | [] | stored as strings on read, output ints; 0 all,1 tv,2 date,3 movie,4 unknown |
| is_active | bool | 0 | |

### 3.5 `[indexers]` -> `[[<name>]]` (ConfigIndexer, :616-628)
name (written); host str ""; api_key password ""; api_path str "/api"; enable bool 1; notes str "".

## 4. Constants referenced by defaults (constants.py)
DEF_HOST="127.0.0.1" (:76), DEF_PORT=8080 (:77), DEF_DOWNLOAD_DIR=`Downloads/incomplete` (:64), DEF_COMPLETE_DIR=`Downloads/complete` (:65), DEF_ADMIN_DIR="admin" (:66), DEF_NZBBACK_DIR="" (:67), DEF_STD_WEB_COLOR="Auto" (:73), DEF_INI_FILE="sabnzbd.ini" (:75), DEF_SCANRATE=5 (:89), DEF_HTTPS_CERT_FILE="server.cert" (:90), DEF_HTTPS_KEY_FILE="server.key" (:91), DEF_FOLDER_MAX=246 (:33), DEF_DOWNLOAD_FREE="500M" (:84, = DEF_ARTICLE_CACHE_DEFAULT), DEF_ARTICLE_CACHE_MAX="1G", DEF_SORTER_RENAME_SIZE="50M", DEF_PIPELINING_REQUESTS=2.
Platform-dependent bool defaults: `ncenter_enable` = is macOS; `acenter_enable` = is Windows; `ntfosd_enable` = not Windows and not macOS.
Also `cache_limit` default "" until conversion 1 fills it (empty on Linux if memory unknown). `selftest_host`, etc below.

## 5. Complete option table (cfg.py, flat sections)
Columns: section | key (as in INI) | type | default | constraints (min/max/validator/flags) | source | python var.
Type `int`/`float` is derived from the Python default (int default => int option). `validation=` names are defined in cfg.py:83-387 (see 2.3). Flags: `public=False` hidden from API; `protect=True` not settable remotely. Bool defaults are 0/1. Note `[misc] schedlines` is the INI key for var `schedules` (list of schedule strings). `[misc] nomedia_marker` is var `marker_file`; `[misc] check_new_rel` is `version_check`; `[misc] auto_browser`=`autobrowser`; `[misc] host`=`web_host`; `[misc] port`=`web_port`; `[misc] auto_disconnect`=`autodisconnect`; `[logging] max_log_size`=`log_size`.
Total registered flat options: 322 (excluding per-subsection options in section 3).

| section | key | type | default | constraints | source | var |
|---|---|---|---|---|---|---|
| misc | `config_conversion_version` | int | `0` |  | cfg.py:395 | `config_conversion_version` |
| misc | `helpful_warnings` | bool | `1` |  | cfg.py:398 | `helpful_warnings` |
| misc | `queue_complete` | str | `""` |  | cfg.py:400 | `queue_complete` |
| misc | `queue_complete_pers` | bool | `0` |  | cfg.py:401 | `queue_complete_pers` |
| misc | `bandwidth_perc` | int | `100` | min=0; max=100 | cfg.py:402 | `bandwidth_perc` |
| misc | `refresh_rate` | int | `0` |  | cfg.py:403 | `refresh_rate` |
| misc | `interface_settings` | str | `""` |  | cfg.py:404 | `interface_settings` |
| logging | `log_level` | int | `1` | min=-1; max=2 | cfg.py:405 | `log_level` |
| logging | `max_log_size` | int | `5242880` |  | cfg.py:406 | `log_size` |
| logging | `log_backups` | int | `5` | min=1; max=1024 | cfg.py:407 | `log_backups` |
| misc | `queue_limit` | int | `20` | min=0 | cfg.py:408 | `queue_limit` |
| misc | `config_lock` | bool | `0` |  | cfg.py:410 | `configlock` |
| misc | `fixed_ports` | bool | `0` | public=False | cfg.py:416 | `fixed_ports` |
| misc | `notified_new_skin` | int | `0` |  | cfg.py:417 | `notified_new_skin` |
| misc | `direct_unpack_tested` | bool | `0` | public=False | cfg.py:418 | `direct_unpack_tested` |
| misc | `sorters_converted` | bool | `0` | public=False | cfg.py:419 | `sorters_converted` |
| misc | `check_new_rel` | int | `1` |  | cfg.py:425 | `version_check` |
| misc | `auto_browser` | bool | `1` |  | cfg.py:426 | `autobrowser` |
| misc | `language` | str | `'en'` |  | cfg.py:427 | `language` |
| misc | `enable_https_verification` | bool | `1` |  | cfg.py:428 | `enable_https_verification` |
| misc | `host` | str | `DEF_HOST` | validation=validate_host | cfg.py:429 | `web_host` |
| misc | `port` | int | `DEF_PORT` | min=0; max=65535 | cfg.py:430 | `web_port` |
| misc | `https_port` | str | `""` |  | cfg.py:431 | `https_port` |
| misc | `username` | str | `""` |  | cfg.py:432 | `username` |
| misc | `password` | password | `""` |  | cfg.py:433 | `password` |
| misc | `bandwidth_max` | str | `""` |  | cfg.py:434 | `bandwidth_max` |
| misc | `cache_limit` | str | `""` |  | cfg.py:435 | `cache_limit` |
| misc | `web_color` | str | `DEF_STD_WEB_COLOR` | validation=validate_color_scheme | cfg.py:436 | `web_color` |
| misc | `https_cert` | dir | `DEF_HTTPS_CERT_FILE` | create=False | cfg.py:437 | `https_cert` |
| misc | `https_key` | dir | `DEF_HTTPS_KEY_FILE` | create=False | cfg.py:438 | `https_key` |
| misc | `https_chain` | dir | `""` | create=False | cfg.py:439 | `https_chain` |
| misc | `enable_https` | bool | `0` |  | cfg.py:440 | `enable_https` |
| misc | `inet_exposure` | int | `0` | protect=True | cfg.py:442 | `inet_exposure` |
| misc | `api_key` | str | `create_api_key()` |  | cfg.py:443 | `api_key` |
| misc | `nzb_key` | str | `create_api_key()` |  | cfg.py:444 | `nzb_key` |
| misc | `socks5_proxy_url` | str | `""` |  | cfg.py:445 | `socks5_proxy_url` |
| misc | `permissions` | str | `""` | validation=validate_permissions | cfg.py:450 | `permissions` |
| misc | `download_dir` | dir | `DEF_DOWNLOAD_DIR` | validation=validate_download_vs_complete_dir; create=False; apply_permissions=True | cfg.py:451 | `download_dir` |
| misc | `download_free` | str | `DEF_DOWNLOAD_FREE` |  | cfg.py:459 | `download_free` |
| misc | `complete_dir` | dir | `DEF_COMPLETE_DIR` | validation=validate_download_vs_complete_dir; create=False; apply_permissions=True | cfg.py:460 | `complete_dir` |
| misc | `complete_free` | str | `""` |  | cfg.py:468 | `complete_free` |
| misc | `fulldisk_autoresume` | bool | `0` |  | cfg.py:469 | `fulldisk_autoresume` |
| misc | `script_dir` | dir | `""` | validation=validate_scriptdir_not_appdir; writable=False | cfg.py:470 | `script_dir` |
| misc | `nzb_backup_dir` | dir | `DEF_NZBBACK_DIR` |  | cfg.py:471 | `nzb_backup_dir` |
| misc | `admin_dir` | dir | `DEF_ADMIN_DIR` | validation=validate_safedir | cfg.py:472 | `admin_dir` |
| misc | `backup_dir` | dir | `""` |  | cfg.py:473 | `backup_dir` |
| misc | `dirscan_dir` | dir | `""` | writable=False | cfg.py:474 | `dirscan_dir` |
| misc | `dirscan_speed` | int | `DEF_SCANRATE` | min=0; max=3600 | cfg.py:475 | `dirscan_speed` |
| misc | `password_file` | dir | `''` | create=False | cfg.py:476 | `password_file` |
| misc | `log_dir` | dir | `'logs'` | validation=validate_default_if_empty | cfg.py:477 | `log_dir` |
| misc | `max_art_tries` | int | `3` | min=2 | cfg.py:483 | `max_art_tries` |
| misc | `top_only` | bool | `0` |  | cfg.py:484 | `top_only` |
| misc | `sfv_check` | bool | `1` |  | cfg.py:485 | `sfv_check` |
| misc | `script_can_fail` | bool | `0` |  | cfg.py:486 | `script_can_fail` |
| misc | `enable_recursive` | bool | `1` |  | cfg.py:487 | `enable_recursive` |
| misc | `flat_unpack` | bool | `0` |  | cfg.py:488 | `flat_unpack` |
| misc | `pre_check` | bool | `0` |  | cfg.py:489 | `pre_check` |
| misc | `nice` | str | `""` | validation=clean_nice_ionice_parameters | cfg.py:490 | `nice` |
| misc | `win_process_prio` | int | `3` |  | cfg.py:491 | `win_process_prio` |
| misc | `ionice` | str | `""` | validation=clean_nice_ionice_parameters | cfg.py:492 | `ionice` |
| misc | `fail_hopeless_jobs` | bool | `1` |  | cfg.py:493 | `fail_hopeless_jobs` |
| misc | `fast_fail` | bool | `1` |  | cfg.py:494 | `fast_fail` |
| misc | `auto_disconnect` | bool | `1` |  | cfg.py:495 | `autodisconnect` |
| misc | `pre_script` | str | `'None'` | validation=validate_script | cfg.py:496 | `pre_script` |
| misc | `end_queue_script` | str | `'None'` | validation=validate_script | cfg.py:497 | `end_queue_script` |
| misc | `no_dupes` | int | `0` |  | cfg.py:498 | `no_dupes` |
| misc | `no_series_dupes` | int | `0` |  | cfg.py:499 # Kept for converting to no_smart_dupes | `no_series_dupes` |
| misc | `no_smart_dupes` | int | `0` |  | cfg.py:500 | `no_smart_dupes` |
| misc | `dupes_propercheck` | bool | `1` |  | cfg.py:501 | `dupes_propercheck` |
| misc | `pause_on_pwrar` | int | `1` |  | cfg.py:502 | `pause_on_pwrar` |
| misc | `ignore_samples` | bool | `0` |  | cfg.py:503 | `ignore_samples` |
| misc | `deobfuscate_final_filenames` | bool | `1` |  | cfg.py:504 | `deobfuscate_final_filenames` |
| misc | `auto_sort` | str | `""` |  | cfg.py:505 | `auto_sort` |
| misc | `direct_unpack` | bool | `0` |  | cfg.py:506 | `direct_unpack` |
| misc | `propagation_delay` | int | `0` | min=0 | cfg.py:507 | `propagation_delay` |
| misc | `folder_rename` | bool | `1` |  | cfg.py:508 | `folder_rename` |
| misc | `replace_spaces` | bool | `0` |  | cfg.py:509 | `replace_spaces` |
| misc | `replace_underscores` | bool | `0` |  | cfg.py:510 | `replace_underscores` |
| misc | `replace_dots` | bool | `0` |  | cfg.py:511 | `replace_dots` |
| misc | `safe_postproc` | bool | `1` |  | cfg.py:512 | `safe_postproc` |
| misc | `pause_on_post_processing` | bool | `0` |  | cfg.py:513 | `pause_on_post_processing` |
| misc | `enable_all_par` | bool | `0` |  | cfg.py:514 | `enable_all_par` |
| misc | `sanitize_safe` | bool | `0` |  | cfg.py:515 | `sanitize_safe` |
| misc | `cleanup_list` | list | `[]` | validation=cleanup_list_validator | cfg.py:516 | `cleanup_list` |
| misc | `unwanted_extensions` | list | `[]` | validation=lower_case_ext | cfg.py:517 | `unwanted_extensions` |
| misc | `action_on_unwanted_extensions` | int | `0` |  | cfg.py:518 | `action_on_unwanted_extensions` |
| misc | `unwanted_extensions_mode` | int | `0` |  | cfg.py:519 | `unwanted_extensions_mode` |
| misc | `new_nzb_on_failure` | bool | `0` |  | cfg.py:520 | `new_nzb_on_failure` |
| misc | `history_retention` | str | `'0'` |  | cfg.py:521 # Kept for converting to split option | `history_retention` |
| misc | `history_retention_option` | str | `'all'` |  | cfg.py:522 | `history_retention_option` |
| misc | `history_retention_number` | int | `0` | min=1 | cfg.py:523 | `history_retention_number` |
| misc | `quota_size` | str | `""` |  | cfg.py:525 | `quota_size` |
| misc | `quota_day` | str | `""` |  | cfg.py:526 | `quota_day` |
| misc | `quota_resume` | bool | `0` |  | cfg.py:527 | `quota_resume` |
| misc | `quota_period` | str | `'m'` |  | cfg.py:528 | `quota_period` |
| misc | `enable_tv_sorting` | bool | `0` | public=False | cfg.py:533 | `enable_tv_sorting` |
| misc | `tv_sort_string` | str | `""` | public=False | cfg.py:534 | `tv_sort_string` |
| misc | `tv_categories` | list | `['tv']` | public=False | cfg.py:535 | `tv_categories` |
| misc | `enable_movie_sorting` | bool | `0` | public=False | cfg.py:537 | `enable_movie_sorting` |
| misc | `movie_sort_string` | str | `""` | public=False | cfg.py:538 | `movie_sort_string` |
| misc | `movie_sort_extra` | str | `'-cd%1'` | public=False; strip=False | cfg.py:539 | `movie_sort_extra` |
| misc | `movie_categories` | list | `['movies']` | public=False | cfg.py:540 | `movie_categories` |
| misc | `enable_date_sorting` | bool | `0` | public=False | cfg.py:542 | `enable_date_sorting` |
| misc | `date_sort_string` | str | `""` | public=False | cfg.py:543 | `date_sort_string` |
| misc | `date_categories` | list | `['tv']` | public=False | cfg.py:544 | `date_categories` |
| misc | `enable_nzbsearch` | bool | `1` |  | cfg.py:549 | `enable_nzbsearch` |
| misc | `schedlines` | list | `[]` |  | cfg.py:550 | `schedules` |
| misc | `rss_rate` | int | `60` | min=15; max=24 * 60 | cfg.py:551 | `rss_rate` |
| misc | `ampm` | bool | `0` |  | cfg.py:557 | `ampm` |
| misc | `start_paused` | bool | `0` |  | cfg.py:558 | `start_paused` |
| misc | `preserve_paused_state` | bool | `0` |  | cfg.py:559 | `preserve_paused_state` |
| misc | `enable_par_cleanup` | bool | `1` |  | cfg.py:560 | `enable_par_cleanup` |
| misc | `process_unpacked_par2` | bool | `1` |  | cfg.py:561 | `process_unpacked_par2` |
| misc | `enable_unrar` | bool | `1` |  | cfg.py:562 | `enable_unrar` |
| misc | `enable_7zip` | bool | `1` |  | cfg.py:563 | `enable_7zip` |
| misc | `enable_filejoin` | bool | `1` |  | cfg.py:564 | `enable_filejoin` |
| misc | `enable_tsjoin` | bool | `1` |  | cfg.py:565 | `enable_tsjoin` |
| misc | `enable_tar` | bool | `1` |  | cfg.py:566 | `enable_tar` |
| misc | `overwrite_files` | bool | `0` |  | cfg.py:567 | `overwrite_files` |
| misc | `ignore_unrar_dates` | bool | `0` |  | cfg.py:568 | `ignore_unrar_dates` |
| misc | `backup_for_duplicates` | bool | `0` |  | cfg.py:569 | `backup_for_duplicates` |
| misc | `wait_for_dfolder` | bool | `0` |  | cfg.py:570 | `wait_for_dfolder` |
| misc | `rss_filenames` | bool | `0` |  | cfg.py:571 | `rss_filenames` |
| misc | `api_logging` | bool | `1` |  | cfg.py:572 | `api_logging` |
| misc | `disable_archive` | bool | `0` |  | cfg.py:573 | `disable_archive` |
| misc | `warn_dupl_jobs` | bool | `0` |  | cfg.py:574 | `warn_dupl_jobs` |
| misc | `keep_awake` | bool | `1` |  | cfg.py:576 | `keep_awake` |
| misc | `tray_icon` | bool | `1` |  | cfg.py:577 | `tray_icon` |
| misc | `allow_incomplete_nzb` | bool | `0` |  | cfg.py:578 | `allow_incomplete_nzb` |
| misc | `enable_broadcast` | bool | `1` |  | cfg.py:579 | `enable_broadcast` |
| misc | `ipv6_hosting` | bool | `0` |  | cfg.py:580 | `ipv6_hosting` |
| misc | `ipv6_staging` | bool | `0` |  | cfg.py:581 | `ipv6_staging` |
| misc | `api_warnings` | bool | `1` | protect=True | cfg.py:582 | `api_warnings` |
| misc | `no_penalties` | bool | `0` |  | cfg.py:583 | `no_penalties` |
| misc | `x_frame_options` | bool | `1` |  | cfg.py:584 | `x_frame_options` |
| misc | `allow_old_ssl_tls` | bool | `0` |  | cfg.py:585 | `allow_old_ssl_tls` |
| misc | `enable_season_sorting` | bool | `1` |  | cfg.py:586 | `enable_season_sorting` |
| misc | `verify_xff_header` | bool | `1` | protect=True | cfg.py:587 | `verify_xff_header` |
| misc | `direct_write` | bool | `1` |  | cfg.py:588 | `direct_write` |
| misc | `direct_decode` | bool | `1` |  | cfg.py:589 | `direct_decode` |
| misc | `par2_quick_verify` | bool | `1` |  | cfg.py:590 | `par2_quick_verify` |
| misc | `par2_threads` | int | `0` | min=0 | cfg.py:591 | `par2_threads` |
| misc | `par2_file_threads` | int | `0` | min=0 | cfg.py:592 | `par2_file_threads` |
| misc | `rss_odd_titles` | list | `['nzbindex.nl/', 'nzbindex.com/', 'nzbclub.com/']` |  | cfg.py:595 | `rss_odd_titles` |
| misc | `quick_check_ext_ignore` | list | `['nfo', 'sfv', 'srr']` | validation=lower_case_ext | cfg.py:596 | `quick_check_ext_ignore` |
| misc | `req_completion_rate` | float | `100.2` | min=100; max=200 | cfg.py:597 | `req_completion_rate` |
| misc | `selftest_host` | str | `'self-test.sabnzbd.org'` |  | cfg.py:598 | `selftest_host` |
| misc | `movie_rename_limit` | str | `'100M'` |  | cfg.py:599 | `movie_rename_limit` |
| misc | `episode_rename_limit` | str | `'20M'` |  | cfg.py:600 | `episode_rename_limit` |
| misc | `size_limit` | str | `'0'` |  | cfg.py:601 | `size_limit` |
| misc | `direct_unpack_threads` | int | `3` | min=1 | cfg.py:602 | `direct_unpack_threads` |
| misc | `history_limit` | int | `10` | min=0 | cfg.py:603 | `history_limit` |
| misc | `wait_ext_drive` | int | `5` | min=1; max=60 | cfg.py:604 | `wait_ext_drive` |
| misc | `max_foldername_length` | int | `DEF_FOLDER_MAX` | min=20; max=65000 | cfg.py:605 | `max_foldername_length` |
| misc | `nomedia_marker` | str | `""` |  | cfg.py:606 | `marker_file` |
| misc | `ipv6_servers` | bool | `1` |  | cfg.py:607 | `ipv6_servers` |
| misc | `url_base` | str | `''` | validation=validate_url_base | cfg.py:608 | `url_base` |
| misc | `host_whitelist` | list | `[]` | validation=all_lowercase | cfg.py:609 | `host_whitelist` |
| misc | `local_ranges` | list | `[]` | protect=True | cfg.py:610 | `local_ranges` |
| misc | `xff_trusted_hosts` | list | `[]` | protect=True | cfg.py:611 | `xff_trusted_hosts` |
| misc | `max_url_retries` | int | `10` | min=1 | cfg.py:612 | `max_url_retries` |
| misc | `downloader_sleep_time` | int | `10` | min=0 | cfg.py:613 | `downloader_sleep_time` |
| misc | `receive_threads` | int | `2` | min=1 | cfg.py:614 | `receive_threads` |
| misc | `switchinterval` | float | `0.005` | min=0.001 | cfg.py:615 | `switchinterval` |
| misc | `ssdp_broadcast_interval` | int | `15` | min=1; max=600 | cfg.py:616 | `ssdp_broadcast_interval` |
| misc | `ext_rename_ignore` | list | `[]` | validation=lower_case_ext | cfg.py:617 | `ext_rename_ignore` |
| misc | `unrar_parameters` | str | `""` | validation=supported_unrar_parameters | cfg.py:618 | `unrar_parameters` |
| misc | `outgoing_nntp_ip` | str | `""` |  | cfg.py:619 | `outgoing_nntp_ip` |
| misc | `email_server` | str | `""` | validation=validate_server | cfg.py:626 | `email_server` |
| misc | `email_to` | list | `[]` | validation=validate_email | cfg.py:627 | `email_to` |
| misc | `email_from` | str | `""` | validation=validate_email | cfg.py:628 | `email_from` |
| misc | `email_account` | str | `""` |  | cfg.py:629 | `email_account` |
| misc | `email_pwd` | password | `""` |  | cfg.py:630 | `email_pwd` |
| misc | `email_endjob` | int | `0` | min=0; max=2 | cfg.py:631 | `email_endjob` |
| misc | `email_full` | bool | `0` |  | cfg.py:632 | `email_full` |
| misc | `email_dir` | dir | `""` | protect=True | cfg.py:634 | `email_dir` |
| misc | `email_rss` | bool | `0` |  | cfg.py:635 | `email_rss` |
| misc | `email_cats` | list | `['*']` |  | cfg.py:636 | `email_cats` |
| ncenter | `ncenter_enable` | bool | `sabnzbd.MACOS (expr)` |  | cfg.py:639 | `ncenter_enable` |
| ncenter | `ncenter_cats` | list | `['*']` |  | cfg.py:640 | `ncenter_cats` |
| ncenter | `ncenter_prio_startup` | bool | `0` |  | cfg.py:641 | `ncenter_prio_startup` |
| ncenter | `ncenter_prio_download` | bool | `0` |  | cfg.py:642 | `ncenter_prio_download` |
| ncenter | `ncenter_prio_pause_resume` | bool | `0` |  | cfg.py:643 | `ncenter_prio_pause_resume` |
| ncenter | `ncenter_prio_pp` | bool | `0` |  | cfg.py:644 | `ncenter_prio_pp` |
| ncenter | `ncenter_prio_complete` | bool | `1` |  | cfg.py:645 | `ncenter_prio_complete` |
| ncenter | `ncenter_prio_failed` | bool | `1` |  | cfg.py:646 | `ncenter_prio_failed` |
| ncenter | `ncenter_prio_disk_full` | bool | `1` |  | cfg.py:647 | `ncenter_prio_disk_full` |
| ncenter | `ncenter_prio_quota` | bool | `1` |  | cfg.py:648 | `ncenter_prio_quota` |
| ncenter | `ncenter_prio_new_login` | bool | `0` |  | cfg.py:649 | `ncenter_prio_new_login` |
| ncenter | `ncenter_prio_warning` | bool | `0` |  | cfg.py:650 | `ncenter_prio_warning` |
| ncenter | `ncenter_prio_error` | bool | `0` |  | cfg.py:651 | `ncenter_prio_error` |
| ncenter | `ncenter_prio_queue_done` | bool | `0` |  | cfg.py:652 | `ncenter_prio_queue_done` |
| ncenter | `ncenter_prio_other` | bool | `1` |  | cfg.py:653 | `ncenter_prio_other` |
| acenter | `acenter_enable` | bool | `sabnzbd.WINDOWS (expr)` |  | cfg.py:656 | `acenter_enable` |
| acenter | `acenter_cats` | list | `['*']` |  | cfg.py:657 | `acenter_cats` |
| acenter | `acenter_prio_startup` | bool | `0` |  | cfg.py:658 | `acenter_prio_startup` |
| acenter | `acenter_prio_download` | bool | `0` |  | cfg.py:659 | `acenter_prio_download` |
| acenter | `acenter_prio_pause_resume` | bool | `0` |  | cfg.py:660 | `acenter_prio_pause_resume` |
| acenter | `acenter_prio_pp` | bool | `0` |  | cfg.py:661 | `acenter_prio_pp` |
| acenter | `acenter_prio_complete` | bool | `1` |  | cfg.py:662 | `acenter_prio_complete` |
| acenter | `acenter_prio_failed` | bool | `1` |  | cfg.py:663 | `acenter_prio_failed` |
| acenter | `acenter_prio_disk_full` | bool | `1` |  | cfg.py:664 | `acenter_prio_disk_full` |
| acenter | `acenter_prio_quota` | bool | `1` |  | cfg.py:665 | `acenter_prio_quota` |
| acenter | `acenter_prio_new_login` | bool | `0` |  | cfg.py:666 | `acenter_prio_new_login` |
| acenter | `acenter_prio_warning` | bool | `0` |  | cfg.py:667 | `acenter_prio_warning` |
| acenter | `acenter_prio_error` | bool | `0` |  | cfg.py:668 | `acenter_prio_error` |
| acenter | `acenter_prio_queue_done` | bool | `0` |  | cfg.py:669 | `acenter_prio_queue_done` |
| acenter | `acenter_prio_other` | bool | `1` |  | cfg.py:670 | `acenter_prio_other` |
| ntfosd | `ntfosd_enable` | bool | `not sabnzbd.WINDOWS and (not sabnzbd.MACOS) (expr)` |  | cfg.py:673 | `ntfosd_enable` |
| ntfosd | `ntfosd_cats` | list | `['*']` |  | cfg.py:674 | `ntfosd_cats` |
| ntfosd | `ntfosd_prio_startup` | bool | `0` |  | cfg.py:675 | `ntfosd_prio_startup` |
| ntfosd | `ntfosd_prio_download` | bool | `0` |  | cfg.py:676 | `ntfosd_prio_download` |
| ntfosd | `ntfosd_prio_pause_resume` | bool | `0` |  | cfg.py:677 | `ntfosd_prio_pause_resume` |
| ntfosd | `ntfosd_prio_pp` | bool | `0` |  | cfg.py:678 | `ntfosd_prio_pp` |
| ntfosd | `ntfosd_prio_complete` | bool | `1` |  | cfg.py:679 | `ntfosd_prio_complete` |
| ntfosd | `ntfosd_prio_failed` | bool | `1` |  | cfg.py:680 | `ntfosd_prio_failed` |
| ntfosd | `ntfosd_prio_disk_full` | bool | `1` |  | cfg.py:681 | `ntfosd_prio_disk_full` |
| ntfosd | `ntfosd_prio_quota` | bool | `1` |  | cfg.py:682 | `ntfosd_prio_quota` |
| ntfosd | `ntfosd_prio_new_login` | bool | `0` |  | cfg.py:683 | `ntfosd_prio_new_login` |
| ntfosd | `ntfosd_prio_warning` | bool | `0` |  | cfg.py:684 | `ntfosd_prio_warning` |
| ntfosd | `ntfosd_prio_error` | bool | `0` |  | cfg.py:685 | `ntfosd_prio_error` |
| ntfosd | `ntfosd_prio_queue_done` | bool | `0` |  | cfg.py:686 | `ntfosd_prio_queue_done` |
| ntfosd | `ntfosd_prio_other` | bool | `1` |  | cfg.py:687 | `ntfosd_prio_other` |
| prowl | `prowl_enable` | bool | `0` |  | cfg.py:690 | `prowl_enable` |
| prowl | `prowl_cats` | list | `['*']` |  | cfg.py:691 | `prowl_cats` |
| prowl | `prowl_apikey` | str | `""` |  | cfg.py:692 | `prowl_apikey` |
| prowl | `prowl_prio_startup` | int | `-3` |  | cfg.py:693 | `prowl_prio_startup` |
| prowl | `prowl_prio_download` | int | `-3` |  | cfg.py:694 | `prowl_prio_download` |
| prowl | `prowl_prio_pause_resume` | int | `-3` |  | cfg.py:695 | `prowl_prio_pause_resume` |
| prowl | `prowl_prio_pp` | int | `-3` |  | cfg.py:696 | `prowl_prio_pp` |
| prowl | `prowl_prio_complete` | int | `0` |  | cfg.py:697 | `prowl_prio_complete` |
| prowl | `prowl_prio_failed` | int | `1` |  | cfg.py:698 | `prowl_prio_failed` |
| prowl | `prowl_prio_disk_full` | int | `1` |  | cfg.py:699 | `prowl_prio_disk_full` |
| prowl | `prowl_prio_quota` | int | `0` |  | cfg.py:700 | `prowl_prio_quota` |
| prowl | `prowl_prio_new_login` | int | `-3` |  | cfg.py:701 | `prowl_prio_new_login` |
| prowl | `prowl_prio_warning` | int | `-3` |  | cfg.py:702 | `prowl_prio_warning` |
| prowl | `prowl_prio_error` | int | `-3` |  | cfg.py:703 | `prowl_prio_error` |
| prowl | `prowl_prio_queue_done` | int | `-3` |  | cfg.py:704 | `prowl_prio_queue_done` |
| prowl | `prowl_prio_other` | int | `0` |  | cfg.py:705 | `prowl_prio_other` |
| pushover | `pushover_token` | str | `""` |  | cfg.py:708 | `pushover_token` |
| pushover | `pushover_userkey` | str | `""` |  | cfg.py:709 | `pushover_userkey` |
| pushover | `pushover_device` | str | `""` |  | cfg.py:710 | `pushover_device` |
| pushover | `pushover_emergency_expire` | int | `3600` |  | cfg.py:711 | `pushover_emergency_expire` |
| pushover | `pushover_emergency_retry` | int | `60` |  | cfg.py:712 | `pushover_emergency_retry` |
| pushover | `pushover_enable` | bool | `0` |  | cfg.py:713 | `pushover_enable` |
| pushover | `pushover_cats` | list | `['*']` |  | cfg.py:714 | `pushover_cats` |
| pushover | `pushover_prio_startup` | int | `-3` |  | cfg.py:715 | `pushover_prio_startup` |
| pushover | `pushover_prio_download` | int | `-2` |  | cfg.py:716 | `pushover_prio_download` |
| pushover | `pushover_prio_pause_resume` | int | `-2` |  | cfg.py:717 | `pushover_prio_pause_resume` |
| pushover | `pushover_prio_pp` | int | `-3` |  | cfg.py:718 | `pushover_prio_pp` |
| pushover | `pushover_prio_complete` | int | `-1` |  | cfg.py:719 | `pushover_prio_complete` |
| pushover | `pushover_prio_failed` | int | `-1` |  | cfg.py:720 | `pushover_prio_failed` |
| pushover | `pushover_prio_disk_full` | int | `1` |  | cfg.py:721 | `pushover_prio_disk_full` |
| pushover | `pushover_prio_quota` | int | `-1` |  | cfg.py:722 | `pushover_prio_quota` |
| pushover | `pushover_prio_new_login` | int | `-3` |  | cfg.py:723 | `pushover_prio_new_login` |
| pushover | `pushover_prio_warning` | int | `1` |  | cfg.py:724 | `pushover_prio_warning` |
| pushover | `pushover_prio_error` | int | `1` |  | cfg.py:725 | `pushover_prio_error` |
| pushover | `pushover_prio_queue_done` | int | `-3` |  | cfg.py:726 | `pushover_prio_queue_done` |
| pushover | `pushover_prio_other` | int | `-1` |  | cfg.py:727 | `pushover_prio_other` |
| pushbullet | `pushbullet_enable` | bool | `0` |  | cfg.py:730 | `pushbullet_enable` |
| pushbullet | `pushbullet_cats` | list | `['*']` |  | cfg.py:731 | `pushbullet_cats` |
| pushbullet | `pushbullet_apikey` | str | `""` |  | cfg.py:732 | `pushbullet_apikey` |
| pushbullet | `pushbullet_device` | str | `""` |  | cfg.py:733 | `pushbullet_device` |
| pushbullet | `pushbullet_prio_startup` | bool | `0` |  | cfg.py:734 | `pushbullet_prio_startup` |
| pushbullet | `pushbullet_prio_download` | bool | `0` |  | cfg.py:735 | `pushbullet_prio_download` |
| pushbullet | `pushbullet_prio_pause_resume` | bool | `0` |  | cfg.py:736 | `pushbullet_prio_pause_resume` |
| pushbullet | `pushbullet_prio_pp` | bool | `0` |  | cfg.py:737 | `pushbullet_prio_pp` |
| pushbullet | `pushbullet_prio_complete` | bool | `1` |  | cfg.py:738 | `pushbullet_prio_complete` |
| pushbullet | `pushbullet_prio_failed` | bool | `1` |  | cfg.py:739 | `pushbullet_prio_failed` |
| pushbullet | `pushbullet_prio_disk_full` | bool | `1` |  | cfg.py:740 | `pushbullet_prio_disk_full` |
| pushbullet | `pushbullet_prio_quota` | bool | `1` |  | cfg.py:741 | `pushbullet_prio_quota` |
| pushbullet | `pushbullet_prio_new_login` | bool | `0` |  | cfg.py:742 | `pushbullet_prio_new_login` |
| pushbullet | `pushbullet_prio_warning` | bool | `0` |  | cfg.py:743 | `pushbullet_prio_warning` |
| pushbullet | `pushbullet_prio_error` | bool | `0` |  | cfg.py:744 | `pushbullet_prio_error` |
| pushbullet | `pushbullet_prio_queue_done` | bool | `0` |  | cfg.py:745 | `pushbullet_prio_queue_done` |
| pushbullet | `pushbullet_prio_other` | bool | `1` |  | cfg.py:746 | `pushbullet_prio_other` |
| apprise | `apprise_enable` | bool | `0` |  | cfg.py:749 | `apprise_enable` |
| apprise | `apprise_cats` | list | `['*']` |  | cfg.py:750 | `apprise_cats` |
| apprise | `apprise_urls` | str | `""` |  | cfg.py:751 | `apprise_urls` |
| apprise | `apprise_target_startup` | str | `""` |  | cfg.py:752 | `apprise_target_startup` |
| apprise | `apprise_target_startup_enable` | bool | `0` |  | cfg.py:753 | `apprise_target_startup_enable` |
| apprise | `apprise_target_download` | str | `""` |  | cfg.py:754 | `apprise_target_download` |
| apprise | `apprise_target_download_enable` | bool | `0` |  | cfg.py:755 | `apprise_target_download_enable` |
| apprise | `apprise_target_pause_resume` | str | `""` |  | cfg.py:756 | `apprise_target_pause_resume` |
| apprise | `apprise_target_pause_resume_enable` | bool | `0` |  | cfg.py:757 | `apprise_target_pause_resume_enable` |
| apprise | `apprise_target_pp` | str | `""` |  | cfg.py:758 | `apprise_target_pp` |
| apprise | `apprise_target_pp_enable` | bool | `0` |  | cfg.py:759 | `apprise_target_pp_enable` |
| apprise | `apprise_target_complete` | str | `""` |  | cfg.py:760 | `apprise_target_complete` |
| apprise | `apprise_target_complete_enable` | bool | `1` |  | cfg.py:761 | `apprise_target_complete_enable` |
| apprise | `apprise_target_failed` | str | `""` |  | cfg.py:762 | `apprise_target_failed` |
| apprise | `apprise_target_failed_enable` | bool | `1` |  | cfg.py:763 | `apprise_target_failed_enable` |
| apprise | `apprise_target_disk_full` | str | `""` |  | cfg.py:764 | `apprise_target_disk_full` |
| apprise | `apprise_target_disk_full_enable` | bool | `0` |  | cfg.py:765 | `apprise_target_disk_full_enable` |
| apprise | `apprise_target_quota` | str | `""` |  | cfg.py:766 | `apprise_target_quota` |
| apprise | `apprise_target_quota_enable` | bool | `1` |  | cfg.py:767 | `apprise_target_quota_enable` |
| apprise | `apprise_target_new_login` | str | `""` |  | cfg.py:768 | `apprise_target_new_login` |
| apprise | `apprise_target_new_login_enable` | bool | `1` |  | cfg.py:769 | `apprise_target_new_login_enable` |
| apprise | `apprise_target_warning` | str | `""` |  | cfg.py:770 | `apprise_target_warning` |
| apprise | `apprise_target_warning_enable` | bool | `0` |  | cfg.py:771 | `apprise_target_warning_enable` |
| apprise | `apprise_target_error` | str | `""` |  | cfg.py:772 | `apprise_target_error` |
| apprise | `apprise_target_error_enable` | bool | `0` |  | cfg.py:773 | `apprise_target_error_enable` |
| apprise | `apprise_target_queue_done` | str | `""` |  | cfg.py:774 | `apprise_target_queue_done` |
| apprise | `apprise_target_queue_done_enable` | bool | `0` |  | cfg.py:775 | `apprise_target_query_done_enable` |
| apprise | `apprise_target_other` | str | `""` |  | cfg.py:776 | `apprise_target_other` |
| apprise | `apprise_target_other_enable` | bool | `1` |  | cfg.py:777 | `apprise_target_other_enable` |
| nscript | `nscript_enable` | bool | `0` |  | cfg.py:780 | `nscript_enable` |
| nscript | `nscript_cats` | list | `['*']` |  | cfg.py:781 | `nscript_cats` |
| nscript | `nscript_script` | str | `""` | validation=validate_script | cfg.py:782 | `nscript_script` |
| nscript | `nscript_parameters` | str | `""` |  | cfg.py:783 | `nscript_parameters` |
| nscript | `nscript_prio_startup` | bool | `0` |  | cfg.py:784 | `nscript_prio_startup` |
| nscript | `nscript_prio_download` | bool | `0` |  | cfg.py:785 | `nscript_prio_download` |
| nscript | `nscript_prio_pause_resume` | bool | `0` |  | cfg.py:786 | `nscript_prio_pause_resume` |
| nscript | `nscript_prio_pp` | bool | `0` |  | cfg.py:787 | `nscript_prio_pp` |
| nscript | `nscript_prio_complete` | bool | `1` |  | cfg.py:788 | `nscript_prio_complete` |
| nscript | `nscript_prio_failed` | bool | `1` |  | cfg.py:789 | `nscript_prio_failed` |
| nscript | `nscript_prio_disk_full` | bool | `1` |  | cfg.py:790 | `nscript_prio_disk_full` |
| nscript | `nscript_prio_quota` | bool | `1` |  | cfg.py:791 | `nscript_prio_quota` |
| nscript | `nscript_prio_new_login` | bool | `0` |  | cfg.py:792 | `nscript_prio_new_login` |
| nscript | `nscript_prio_warning` | bool | `0` |  | cfg.py:793 | `nscript_prio_warning` |
| nscript | `nscript_prio_error` | bool | `0` |  | cfg.py:794 | `nscript_prio_error` |
| nscript | `nscript_prio_queue_done` | bool | `0` |  | cfg.py:795 | `nscript_prio_queue_done` |
| nscript | `nscript_prio_other` | bool | `1` |  | cfg.py:796 | `nscript_prio_other` |

### Notes on table
- Notification sections follow one template per backend `<name>_enable`, `<name>_cats` (list, default `*`), `<name>_prio_<event>` for events startup, download, pause_resume, pp, complete, failed, disk_full, quota, new_login, warning, error, queue_done, other. Value type: bool for ncenter/acenter/ntfosd/pushbullet/nscript; int priority (-3 off ... 2 emergency, backend-specific) for prowl/pushover. apprise uses `apprise_target_<event>` (str) + `apprise_target_<event>_enable` (bool); note var `apprise_target_query_done_enable` has key `apprise_target_queue_done_enable`. `*_cats` match: `["*"]` or contains job category (notifier.py:154-155).
- `pushover_enable`, `pushbullet_enable`, `apprise_enable`, `nscript_enable` OptionBool default False (0).
- `req_completion_rate` is the only float besides `switchinterval`.
- Test coverage references: tests/test_cfg.py (validators), tests/test_config.py (backup/restore/protected/par_option conversion), tests/data/sabnzbd.basic.ini.
