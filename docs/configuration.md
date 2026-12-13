# Configuration reference

Generated from the settings schema (`crates/fenzbd-config/src/settings/model.rs`); don't edit by hand. Run `FENZBD_UPDATE_DOCS=1 cargo test -p fenzbd-config --test reference` after changing settings.

Each setting can be in `fenzbd.toml` under its path, or in the environment under its variable. See [the design](design/settings.md) for how the two combine. In variables, `{NAME}` is an item's name in upper case.

## Web (`web`)

| Setting | Variable | Default | |
|---|---|---|---|
| `host` | `FENZBD_WEB__HOST` | `"127.0.0.1"` | Host. |
| `port` | `FENZBD_WEB__PORT` | `8080` | Port. |
| `url_base` | `FENZBD_WEB__URL_BASE` |  | URL base. Path prefix when served behind a reverse proxy, e.g. `/fenzbd`. |
| `api_key` | `FENZBD_WEB__API_KEY` |  | API key. Full access to the API. Sonarr, Radarr and others need it. |
| `nzb_key` | `FENZBD_WEB__NZB_KEY` |  | NZB key. Only allows adding NZBs. |
| `username` | `FENZBD_WEB__USERNAME` |  | Username. Empty disables login. |
| `password` | `FENZBD_WEB__PASSWORD` |  | Password. |
| `external_access` | `FENZBD_WEB__EXTERNAL_ACCESS` | `"none"` | External access. What clients outside the local ranges may do. One of `none`, `add`, `queue`, `api`, `web`, `web_no_login`. |
| `local_ranges` | `FENZBD_WEB__LOCAL_RANGES` |  | Local ranges. Networks counted as local. Empty: private and loopback ranges. |
| `allowed_hosts` | `FENZBD_WEB__ALLOWED_HOSTS` |  | Allowed host names. Host names the UI answers to besides IP addresses. Guards against DNS rebinding. |
| `trust_forwarded_for` | `FENZBD_WEB__TRUST_FORWARDED_FOR` | `true` | Trust X-Forwarded-For. Use `X-Forwarded-For` from local proxies to find the client. |
| `block_framing` | `FENZBD_WEB__BLOCK_FRAMING` | `true` | Block framing. Send `X-Frame-Options`, so other sites can't embed the UI. |
| `api_warnings` | `FENZBD_WEB__API_WARNINGS` | `true` | Warn on API errors. Show a warning for rejected API calls. |

## HTTPS (`web.tls`)

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_WEB__TLS__ENABLED` | `false` | Enabled. |
| `port` | `FENZBD_WEB__TLS__PORT` |  | HTTPS port. A second port for HTTPS. Empty: HTTPS on the main port. |
| `cert` | `FENZBD_WEB__TLS__CERT` | `"server.cert"` | Certificate. Generated (self-signed) when missing. |
| `key` | `FENZBD_WEB__TLS__KEY` | `"server.key"` | Key. |
| `chain` | `FENZBD_WEB__TLS__CHAIN` |  | Chain. Intermediate certificates, when the certificate file lacks them. |

## Folders (`paths`)

| Setting | Variable | Default | |
|---|---|---|---|
| `incomplete` | `FENZBD_PATHS__INCOMPLETE` | `"Downloads/incomplete"` | Incomplete. Downloads in progress. |
| `complete` | `FENZBD_PATHS__COMPLETE` | `"Downloads/complete"` | Complete. Finished jobs, in their category's folder. |
| `watch` | `FENZBD_PATHS__WATCH` |  | Watched folder. NZBs dropped here are added. Empty: off. |
| `scripts` | `FENZBD_PATHS__SCRIPTS` |  | Scripts. Post-processing and notification scripts. |
| `nzb_backups` | `FENZBD_PATHS__NZB_BACKUPS` |  | NZB backups. Copies of added NZBs. Empty: off. |
| `data` | `FENZBD_PATHS__DATA` | `"admin"` | Data. Internal state (database, queue). |
| `logs` | `FENZBD_PATHS__LOGS` | `"logs"` | Logs. |
| `email_templates` | `FENZBD_PATHS__EMAIL_TEMPLATES` |  | Email templates. Custom email templates. |
| `passwords` | `FENZBD_PATHS__PASSWORDS` |  | RAR passwords. A file with one password per line, tried on encrypted archives. |
| `backups` | `FENZBD_PATHS__BACKUPS` |  | Settings backups. Empty: the complete folder. |
| `permissions` | `FENZBD_PATHS__PERMISSIONS` |  | Permissions. Octal mode for created files and folders, e.g. `775`. Empty: system default. |

## Downloads (`downloads`)

| Setting | Variable | Default | |
|---|---|---|---|
| `line_speed_bps` | `FENZBD_DOWNLOADS__LINE_SPEED_BPS` | `0` | Line speed. Your connection's maximum. Percentage speed limits are of this. |
| `speed_limit_percent` | `FENZBD_DOWNLOADS__SPEED_LIMIT_PERCENT` | `100` | Speed limit. Limit as a share of the line speed; 100 is no limit. |
| `min_free_bytes` | `FENZBD_DOWNLOADS__MIN_FREE_BYTES` | `524288000` | Minimum free space. Pause when the incomplete folder has less free space. |
| `max_job_bytes` | `FENZBD_DOWNLOADS__MAX_JOB_BYTES` | `0` | Maximum job size. Larger jobs are added paused. 0: no limit. |
| `propagation_delay_mins` | `FENZBD_DOWNLOADS__PROPAGATION_DELAY_MINS` | `0` | Propagation delay. Wait this long after posting before downloading. |
| `pre_check` | `FENZBD_DOWNLOADS__PRE_CHECK` | `false` | Check before download. Check that articles exist before downloading. Slower. |
| `top_only` | `FENZBD_DOWNLOADS__TOP_ONLY` | `false` | One job at a time. Download one job at a time, in order. |
| `auto_sort` | `FENZBD_DOWNLOADS__AUTO_SORT` |  | Automatic sort. Re-sort the queue when jobs are added, e.g. `avg_age desc`. Empty: off. |
| `max_article_tries` | `FENZBD_DOWNLOADS__MAX_ARTICLE_TRIES` | `3` | Article tries. Tries per article across all servers. |
| `fail_hopeless` | `FENZBD_DOWNLOADS__FAIL_HOPELESS` | `true` | Fail hopeless jobs. Fail a job early when it can no longer be completed. |
| `required_completion_percent` | `FENZBD_DOWNLOADS__REQUIRED_COMPLETION_PERCENT` | `100.2` | Required completion. Fail a job when more than this share of articles is missing, counting par2. |
| `fast_fail` | `FENZBD_DOWNLOADS__FAST_FAIL` | `true` | Fail fast. Judge completion from the first articles, before downloading everything. |
| `disconnect_when_idle` | `FENZBD_DOWNLOADS__DISCONNECT_WHEN_IDLE` | `true` | Disconnect when idle. Close server connections when the queue is idle. |
| `keep_paused_on_restart` | `FENZBD_DOWNLOADS__KEEP_PAUSED_ON_RESTART` | `false` | Keep pause across restarts. Restart paused if paused when stopped. |
| `verify_https` | `FENZBD_DOWNLOADS__VERIFY_HTTPS` | `true` | Check HTTPS certificates. Of feeds, NZB URLs and notification services. |
| `watch_interval_secs` | `FENZBD_DOWNLOADS__WATCH_INTERVAL_SECS` | `5` | Watch interval. How often the watched folder is checked. |
| `url_tries` | `FENZBD_DOWNLOADS__URL_TRIES` | `10` | URL tries. Tries to fetch an NZB from a URL. |
| `encrypted` | `FENZBD_DOWNLOADS__ENCRYPTED` | `"pause"` | Encrypted archives. When an archive turns out to be encrypted. One of `pause`, `abort`. |

## Duplicates (`downloads.duplicates`)

| Setting | Variable | Default | |
|---|---|---|---|
| `nzb` | `FENZBD_DOWNLOADS__DUPLICATES__NZB` | `"off"` | Same NZB. An NZB with the same name as one in history. One of `off`, `discard`, `pause`, `fail`, `tag`. |
| `smart` | `FENZBD_DOWNLOADS__DUPLICATES__SMART` | `"off"` | Same release. The same show episode or movie, recognised from the name. One of `off`, `discard`, `pause`, `fail`, `tag`. |
| `proper_is_new` | `FENZBD_DOWNLOADS__DUPLICATES__PROPER_IS_NEW` | `true` | PROPER is new. A PROPER of a downloaded release isn't a duplicate. |

## Unwanted files (`downloads.unwanted`)

| Setting | Variable | Default | |
|---|---|---|---|
| `extensions` | `FENZBD_DOWNLOADS__UNWANTED__EXTENSIONS` |  | Extensions. Extensions, without the dot. |
| `mode` | `FENZBD_DOWNLOADS__UNWANTED__MODE` | `"block"` | List is. Whether the list names unwanted types or the only wanted ones. One of `block`, `allow`. |
| `action` | `FENZBD_DOWNLOADS__UNWANTED__ACTION` | `"off"` | Action. One of `off`, `pause`, `abort`. |

## Quota (`quota`)

| Setting | Variable | Default | |
|---|---|---|---|
| `size_bytes` | `FENZBD_QUOTA__SIZE_BYTES` | `0` | Size. Per period. 0: no quota. |
| `period` | `FENZBD_QUOTA__PERIOD` | `"month"` | Period. One of `day`, `week`, `month`. |
| `reset` | `FENZBD_QUOTA__RESET` |  | Resets at. When the period starts: day of the week (1–7) or month (1–31), and time, e.g. `1 00:00`. |
| `resume` | `FENZBD_QUOTA__RESUME` | `false` | Resume on reset. Resume downloading when a new period starts. |

## Post-processing (`post_processing`)

| Setting | Variable | Default | |
|---|---|---|---|
| `unrar` | `FENZBD_POST_PROCESSING__UNRAR` | `true` | Unpack RAR. |
| `sevenzip` | `FENZBD_POST_PROCESSING__SEVENZIP` | `true` | Unpack 7z. |
| `join_files` | `FENZBD_POST_PROCESSING__JOIN_FILES` | `true` | Join split files. Join `.001`, `.002`… split files. |
| `join_ts` | `FENZBD_POST_PROCESSING__JOIN_TS` | `true` | Join TS files. Join `.ts` split files. |
| `recursive_unpack` | `FENZBD_POST_PROCESSING__RECURSIVE_UNPACK` | `true` | Unpack nested archives. Unpack archives found inside archives. |
| `flat_unpack` | `FENZBD_POST_PROCESSING__FLAT_UNPACK` | `false` | Flatten folders. Unpack into one folder, without the archive's folders. |
| `cleanup_extensions` | `FENZBD_POST_PROCESSING__CLEANUP_EXTENSIONS` |  | Delete after unpack. Extensions deleted after a successful job. |
| `ignore_samples` | `FENZBD_POST_PROCESSING__IGNORE_SAMPLES` | `false` | Delete samples. Delete sample files. |
| `deobfuscate` | `FENZBD_POST_PROCESSING__DEOBFUSCATE` | `true` | Deobfuscate names. Rename obfuscated files to the job name. |
| `rename_folder` | `FENZBD_POST_PROCESSING__RENAME_FOLDER` | `true` | Rename folder when done. Work in `_UNPACK_` folders, renamed when done. |
| `overwrite_files` | `FENZBD_POST_PROCESSING__OVERWRITE_FILES` | `false` | Overwrite files. |
| `safe` | `FENZBD_POST_PROCESSING__SAFE` | `true` | Only verified jobs. Post-process only jobs that verified or repaired. |
| `sfv_check` | `FENZBD_POST_PROCESSING__SFV_CHECK` | `true` | SFV check. Check SFV files when there is no par2. |
| `script_can_fail` | `FENZBD_POST_PROCESSING__SCRIPT_CAN_FAIL` | `false` | Script failure is fine. A failing script doesn't fail the job. |
| `all_par2` | `FENZBD_POST_PROCESSING__ALL_PAR2` | `false` | All par2 up front. Download all par2 files up front instead of as needed. |
| `par2_cleanup` | `FENZBD_POST_PROCESSING__PAR2_CLEANUP` | `true` | Delete par2. Delete par2 files after a successful repair. |
| `unpacked_par2` | `FENZBD_POST_PROCESSING__UNPACKED_PAR2` | `true` | Use unpacked par2. Repair with par2 files found after unpacking. |
| `par2_threads` | `FENZBD_POST_PROCESSING__PAR2_THREADS` | `0` | Repair threads. Threads for repair. 0: one per core. |
| `par2_file_threads` | `FENZBD_POST_PROCESSING__PAR2_FILE_THREADS` | `0` | Verify threads. Files verified at once. 0: automatic. |
| `quick_check_ignore` | `FENZBD_POST_PROCESSING__QUICK_CHECK_IGNORE` | `["nfo","sfv","srr"]` | Quick check ignores. Extensions skipped by the quick check. |
| `rename_ignore` | `FENZBD_POST_PROCESSING__RENAME_IGNORE` |  | Never rename. Extensions never renamed by deobfuscation. |
| `marker_file` | `FENZBD_POST_PROCESSING__MARKER_FILE` |  | Marker file. Write this file into finished folders, e.g. `.nomedia`. Empty: off. |
| `nice` | `FENZBD_POST_PROCESSING__NICE` |  | nice. `nice` arguments for repair and unpack, e.g. `-n 10`. |
| `ionice` | `FENZBD_POST_PROCESSING__IONICE` |  | ionice. `ionice` arguments, e.g. `-c2 -n7`. |
| `replace_spaces` | `FENZBD_POST_PROCESSING__REPLACE_SPACES` | `false` | Spaces to underscores. |
| `replace_dots` | `FENZBD_POST_PROCESSING__REPLACE_DOTS` | `false` | Dots to spaces. |
| `replace_underscores` | `FENZBD_POST_PROCESSING__REPLACE_UNDERSCORES` | `false` | Underscores to spaces. |
| `windows_safe_names` | `FENZBD_POST_PROCESSING__WINDOWS_SAFE_NAMES` | `false` | Windows-safe names. Avoid characters Windows doesn't allow, even elsewhere. |
| `season_sorting` | `FENZBD_POST_PROCESSING__SEASON_SORTING` | `true` | Season packs. Sort TV season packs as seasons, not single episodes. |
| `max_folder_length` | `FENZBD_POST_PROCESSING__MAX_FOLDER_LENGTH` | `246` | Longest folder name. |

## History (`history`)

| Setting | Variable | Default | |
|---|---|---|---|
| `keep` | `FENZBD_HISTORY__KEEP` | `"all"` | Keep. Which finished jobs stay in history. One of `all`, `number`, `days`, `failed`. |
| `keep_count` | `FENZBD_HISTORY__KEEP_COUNT` | `1` | Keep how many. The number of jobs or days for `number` and `days`. |
| `archive` | `FENZBD_HISTORY__ARCHIVE` | `false` | Archive. Hide removed jobs instead of deleting them, so Sonarr and Radarr still find them. |

## RSS (`rss`)

| Setting | Variable | Default | |
|---|---|---|---|
| `interval_mins` | `FENZBD_RSS__INTERVAL_MINS` | `60` | Check every. |
| `use_filenames` | `FENZBD_RSS__USE_FILENAMES` | `false` | Use NZB file names. Name jobs after the NZB file instead of the feed item. |
| `odd_titles` | `FENZBD_RSS__ODD_TITLES` | `["nzbindex.nl/","nzbindex.com/","nzbclub.com/"]` | Odd titles. Feeds whose item titles aren't release names. |

## Logging (`logging`)

| Setting | Variable | Default | |
|---|---|---|---|
| `level` | `FENZBD_LOGGING__LEVEL` | `"info"` | Level. One of `off`, `warning`, `info`, `debug`. |
| `max_bytes` | `FENZBD_LOGGING__MAX_BYTES` | `5242880` | File size. Size of a log file before it rotates. |
| `backups` | `FENZBD_LOGGING__BACKUPS` | `5` | Files kept. |

## Email (`email`)

| Setting | Variable | Default | |
|---|---|---|---|
| `server` | `FENZBD_EMAIL__SERVER` |  | Server. `host:port`. Empty: no email. |
| `from` | `FENZBD_EMAIL__FROM` |  | From. |
| `to` | `FENZBD_EMAIL__TO` |  | To. |
| `username` | `FENZBD_EMAIL__USERNAME` |  | Username. |
| `password` | `FENZBD_EMAIL__PASSWORD` |  | Password. |
| `on_job` | `FENZBD_EMAIL__ON_JOB` | `"never"` | When a job ends. One of `never`, `always`, `failed`. |
| `on_rss` | `FENZBD_EMAIL__ON_RSS` | `false` | On RSS. Mail when RSS adds a job. |
| `on_problems` | `FENZBD_EMAIL__ON_PROBLEMS` | `false` | On problems. Mail when the disk is full or the quota is reached. |
| `categories` | `FENZBD_EMAIL__CATEGORIES` | `["*"]` | Categories. Categories mailed about. `*`: all. |

## Prowl (`notifications.prowl`)

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_NOTIFICATIONS__PROWL__ENABLED` | `false` | Enabled. |
| `api_key` | `FENZBD_NOTIFICATIONS__PROWL__API_KEY` |  | API key. |
| `categories` | `FENZBD_NOTIFICATIONS__PROWL__CATEGORIES` | `["*"]` | Categories. Categories notified about. `*`: all. |
| `events` | `FENZBD_NOTIFICATIONS__PROWL__EVENTS` | `{"complete":0,"failed":1,"disk_full":1,"quota":0,"other":0}` | Events. Priority per event. Events left out are off. One of `startup`, `download`, `pause_resume`, `post_processing`, `complete`, `failed`, `disk_full`, `quota`, `new_login`, `warning`, `error`, `queue_done`, `other`. |

## Pushover (`notifications.pushover`)

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_NOTIFICATIONS__PUSHOVER__ENABLED` | `false` | Enabled. |
| `token` | `FENZBD_NOTIFICATIONS__PUSHOVER__TOKEN` |  | App token. |
| `user_key` | `FENZBD_NOTIFICATIONS__PUSHOVER__USER_KEY` |  | User key. |
| `device` | `FENZBD_NOTIFICATIONS__PUSHOVER__DEVICE` |  | Device. Empty: all devices. |
| `categories` | `FENZBD_NOTIFICATIONS__PUSHOVER__CATEGORIES` | `["*"]` | Categories. Categories notified about. `*`: all. |
| `events` | `FENZBD_NOTIFICATIONS__PUSHOVER__EVENTS` | `{"download":-2,"pause_resume":-2,"complete":-1,"failed":-1,"disk_full":1,"quota":-1,"warning":1,"error":1,"other":-1}` | Events. Priority per event. Events left out are off. One of `startup`, `download`, `pause_resume`, `post_processing`, `complete`, `failed`, `disk_full`, `quota`, `new_login`, `warning`, `error`, `queue_done`, `other`. |
| `emergency_expire_secs` | `FENZBD_NOTIFICATIONS__PUSHOVER__EMERGENCY_EXPIRE_SECS` | `3600` | Emergency expiry. How long emergency (2) notifications repeat. |
| `emergency_retry_secs` | `FENZBD_NOTIFICATIONS__PUSHOVER__EMERGENCY_RETRY_SECS` | `60` | Emergency retry. How often emergency notifications repeat. |

## Pushbullet (`notifications.pushbullet`)

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_NOTIFICATIONS__PUSHBULLET__ENABLED` | `false` | Enabled. |
| `api_key` | `FENZBD_NOTIFICATIONS__PUSHBULLET__API_KEY` |  | API key. |
| `device` | `FENZBD_NOTIFICATIONS__PUSHBULLET__DEVICE` |  | Device. Empty: all devices. |
| `categories` | `FENZBD_NOTIFICATIONS__PUSHBULLET__CATEGORIES` | `["*"]` | Categories. Categories notified about. `*`: all. |
| `events` | `FENZBD_NOTIFICATIONS__PUSHBULLET__EVENTS` | `["complete","failed","disk_full","quota","other"]` | Events. One of `startup`, `download`, `pause_resume`, `post_processing`, `complete`, `failed`, `disk_full`, `quota`, `new_login`, `warning`, `error`, `queue_done`, `other`. |

## Webhooks (`notifications.webhook`)

Apprise API servers and JSON webhooks.

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_NOTIFICATIONS__WEBHOOK__ENABLED` | `false` | Enabled. |
| `urls` | `FENZBD_NOTIFICATIONS__WEBHOOK__URLS` |  | URLs. `apprise(s)://host/token`, `json(s)://host/path` or `http(s)://…`. |
| `categories` | `FENZBD_NOTIFICATIONS__WEBHOOK__CATEGORIES` | `["*"]` | Categories. Categories notified about. `*`: all. |
| `events` | `FENZBD_NOTIFICATIONS__WEBHOOK__EVENTS` | `["complete","failed","quota","new_login","other"]` | Events. One of `startup`, `download`, `pause_resume`, `post_processing`, `complete`, `failed`, `disk_full`, `quota`, `new_login`, `warning`, `error`, `queue_done`, `other`. |
| `event_urls` | `FENZBD_NOTIFICATIONS__WEBHOOK__EVENT_URLS` |  | Per-event URLs. Other URLs for some events, instead of the ones above. One of `startup`, `download`, `pause_resume`, `post_processing`, `complete`, `failed`, `disk_full`, `quota`, `new_login`, `warning`, `error`, `queue_done`, `other`. |

## Script (`notifications.script`)

A script run for each notification.

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_NOTIFICATIONS__SCRIPT__ENABLED` | `false` | Enabled. |
| `script` | `FENZBD_NOTIFICATIONS__SCRIPT__SCRIPT` |  | Script. In the scripts folder. |
| `arguments` | `FENZBD_NOTIFICATIONS__SCRIPT__ARGUMENTS` |  | Arguments. |
| `categories` | `FENZBD_NOTIFICATIONS__SCRIPT__CATEGORIES` | `["*"]` | Categories. Categories notified about. `*`: all. |
| `events` | `FENZBD_NOTIFICATIONS__SCRIPT__EVENTS` | `["complete","failed","disk_full","quota","other"]` | Events. One of `startup`, `download`, `pause_resume`, `post_processing`, `complete`, `failed`, `disk_full`, `quota`, `new_login`, `warning`, `error`, `queue_done`, `other`. |

## Servers (`servers.{name}`)

News servers, by name.

| Setting | Variable | Default | |
|---|---|---|---|
| `display_name` | `FENZBD_SERVERS__{NAME}__DISPLAY_NAME` |  | Display name. Shown instead of the name. |
| `host` | `FENZBD_SERVERS__{NAME}__HOST` |  | Host. |
| `port` | `FENZBD_SERVERS__{NAME}__PORT` | `119` | Port. |
| `tls` | `FENZBD_SERVERS__{NAME}__TLS` | `false` | TLS. |
| `tls_verify` | `FENZBD_SERVERS__{NAME}__TLS_VERIFY` | `"strict"` | Certificate check. One of `none`, `minimal`, `medium`, `strict`. |
| `tls_ciphers` | `FENZBD_SERVERS__{NAME}__TLS_CIPHERS` |  | Ciphers. OpenSSL cipher list. Empty: default. |
| `username` | `FENZBD_SERVERS__{NAME}__USERNAME` |  | Username. |
| `password` | `FENZBD_SERVERS__{NAME}__PASSWORD` |  | Password. |
| `connections` | `FENZBD_SERVERS__{NAME}__CONNECTIONS` | `1` | Connections. |
| `priority` | `FENZBD_SERVERS__{NAME}__PRIORITY` | `0` | Priority. 0 is tried first. Higher numbers are tried when lower ones lack an article. |
| `enabled` | `FENZBD_SERVERS__{NAME}__ENABLED` | `true` | Enabled. |
| `required` | `FENZBD_SERVERS__{NAME}__REQUIRED` | `false` | Required. Jobs wait while it is unavailable. |
| `optional` | `FENZBD_SERVERS__{NAME}__OPTIONAL` | `false` | Optional. Skipped for a while after errors, instead of retried. |
| `timeout_secs` | `FENZBD_SERVERS__{NAME}__TIMEOUT_SECS` | `60` | Timeout. |
| `pipelining` | `FENZBD_SERVERS__{NAME}__PIPELINING` | `2` | Pipelining. Requests sent ahead on each connection. |
| `retention_days` | `FENZBD_SERVERS__{NAME}__RETENTION_DAYS` | `0` | Retention. Articles older than this aren't requested here. 0: unlimited. |
| `notes` | `FENZBD_SERVERS__{NAME}__NOTES` |  | Notes. For your records, e.g. a block account's expiry. |

## Categories (`categories.{name}`)

Categories, by name. `default` is used when a job has none.

| Setting | Variable | Default | |
|---|---|---|---|
| `dir` | `FENZBD_CATEGORIES__{NAME}__DIR` |  | Folder. Inside the complete folder unless absolute. Empty: the category's name. |
| `priority` | `FENZBD_CATEGORIES__{NAME}__PRIORITY` | `"default"` | Priority. One of `default`, `paused`, `low`, `normal`, `high`, `force`. |
| `post_processing` | `FENZBD_CATEGORIES__{NAME}__POST_PROCESSING` | `"default"` | Post-processing. One of `default`, `none`, `repair`, `unpack`, `delete`. |
| `script` | `FENZBD_CATEGORIES__{NAME}__SCRIPT` |  | Script. Run after post-processing. Empty: none. |
| `aliases` | `FENZBD_CATEGORIES__{NAME}__ALIASES` |  | Indexer categories. Indexer categories that map here, e.g. `TV*`. |
| `order` | `FENZBD_CATEGORIES__{NAME}__ORDER` | `0` | Order. Position in lists. |

## Feeds (`feeds.{name}`)

RSS feeds, by name.

| Setting | Variable | Default | |
|---|---|---|---|
| `urls` | `FENZBD_FEEDS__{NAME}__URLS` |  | URLs. |
| `enabled` | `FENZBD_FEEDS__{NAME}__ENABLED` | `false` | Enabled. |
| `category` | `FENZBD_FEEDS__{NAME}__CATEGORY` |  | Category. |
| `priority` | `FENZBD_FEEDS__{NAME}__PRIORITY` | `"default"` | Priority. One of `default`, `paused`, `low`, `normal`, `high`, `force`. |
| `post_processing` | `FENZBD_FEEDS__{NAME}__POST_PROCESSING` | `"default"` | Post-processing. One of `default`, `none`, `repair`, `unpack`, `delete`. |
| `script` | `FENZBD_FEEDS__{NAME}__SCRIPT` |  | Script. |
| `fetch_duplicates` | `FENZBD_FEEDS__{NAME}__FETCH_DUPLICATES` | `false` | Fetch duplicates. Add items that are duplicates anyway. |
| `filters` | `FENZBD_FEEDS__{NAME}__FILTERS` |  | Filters. Applied in order; the first that decides wins. |

## Schedules (`schedules.{name}`)

Scheduled actions, by name.

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_SCHEDULES__{NAME}__ENABLED` | `true` | Enabled. |
| `days` | `FENZBD_SCHEDULES__{NAME}__DAYS` |  | Days. Days of the week, 1 (Monday) to 7. Empty: every day. |
| `time` | `FENZBD_SCHEDULES__{NAME}__TIME` | `"00:00"` | Time. `HH:MM`. |
| `action` | `FENZBD_SCHEDULES__{NAME}__ACTION` | `"resume"` | Action. E.g. `pause`, `resume`, `speedlimit`, `pause_post`, `rss_scan`. |
| `argument` | `FENZBD_SCHEDULES__{NAME}__ARGUMENT` |  | Argument. E.g. the limit for `speedlimit`. |

## Sorting (`sorters.{name}`)

Sorting rules, by name.

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_SORTERS__{NAME}__ENABLED` | `false` | Enabled. |
| `pattern` | `FENZBD_SORTERS__{NAME}__PATTERN` |  | Pattern. Folder and file pattern, e.g. `%sn/Season %s/%sn - %sx%0e - %en.%ext`. |
| `categories` | `FENZBD_SORTERS__{NAME}__CATEGORIES` |  | Categories. Categories it applies to. |
| `media` | `FENZBD_SORTERS__{NAME}__MEDIA` |  | Media. Media types it applies to. Empty: all. One of `tv`, `date`, `movie`, `unknown`. |
| `min_size` | `FENZBD_SORTERS__{NAME}__MIN_SIZE` | `"50M"` | Minimum size. Smaller files are left out. Takes units. |
| `part_label` | `FENZBD_SORTERS__{NAME}__PART_LABEL` |  | Part label. Label for multi-part files, e.g. `CD%1`. |
| `order` | `FENZBD_SORTERS__{NAME}__ORDER` | `0` | Order. Position; lower runs first. |

## Indexers (`indexers.{name}`)

Newznab indexers, by name.

| Setting | Variable | Default | |
|---|---|---|---|
| `enabled` | `FENZBD_INDEXERS__{NAME}__ENABLED` | `true` | Enabled. |
| `host` | `FENZBD_INDEXERS__{NAME}__HOST` |  | URL. |
| `api_key` | `FENZBD_INDEXERS__{NAME}__API_KEY` |  | API key. |
| `api_path` | `FENZBD_INDEXERS__{NAME}__API_PATH` | `"/api"` | API path. Usually `/api`. |
| `notes` | `FENZBD_INDEXERS__{NAME}__NOTES` |  | Notes. |
