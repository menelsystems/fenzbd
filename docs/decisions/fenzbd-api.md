# fenzbd-api decisions

- **Engine seam — `Backend` is an `async-trait` object (`Arc<dyn Backend>`) with semantic data types; all sabnzbd string formatting happens in the API crate.** The boxed future per call is negligible next to an HTTP request, and a dyn seam keeps the router non-generic and lets `FakeBackend` (feature `testing`) drive contract tests and UI development. Rarely used extras (notifier tests, orphans, nzbsearch, certs, backup, log) have "not supported" defaults.
- **History — read and written straight from `fenzbd-store` (via `spawn_blocking`); the backend supplies only post-processing items, the history revision and file deletion.** Matches "history comes from the store". History size totals come from the stats (as sabnzbd's BPSMeter sums), not from history rows.
- **Sessions — in memory only (no `sessions.sab`); logins do not survive a restart.** Only token hashes are kept, the 14 day idle / 90 day absolute expiry and credential-fingerprint invalidation are kept. Persisting them is a small store addition if wanted.
- **CSRF — the UI gets the api key injected into `index.html` (lead's UI contract) and calls `/api` with `apikey`, so the session-cookie + `X-SABnzbd-CSRF` path exists for compatibility but the token is not handed out by any endpoint.** `/logout` requires the token.
- **Login failure — HTTP 401 with the login form and message** (sabnzbd re-renders the page). Throttle is 5 failures per client IP, 300 s, 429 + `Retry-After`.
- **`inet_exposure` check with an unresolvable proxy chain — allowed when the call's level is within the exposure, denied (with the reason) otherwise.**
- **XFF trust — peers that are loopback or "local" are trusted when `verify_xff_header` is on** (there is no `xff_trusted_hosts` option in the config crate); the client is the right-most untrusted address.
- **`queue&name=pause|resume` — `nzo_ids` is always a list** (sabnzbd emits `false` when no ids were given).
- **`history` — `limit=0` with `history_limit=0` means unlimited** (sabnzbd's arithmetic returns no database rows in that corner).
- **Gzip of large bodies is not implemented**; `mode=showlog` returns what `Backend::log_file` provides (the backend scrubs secrets).
- **`browse` — adds a `..` parent entry; hidden entries are skipped unless `show_hidden_folders`; no Windows drive list.**
- **`mode=test_server` — hostname/connection/masked-password validation happens in the API crate; a masked password is replaced by the stored password of the named server.**
- **Embedded UI — `rust-embed` over `ui/` (read from disk in debug builds); `build.rs` creates the folder when absent. `mock.js` is excluded. Strict CSP `default-src 'self'; img-src 'self' data:`.**
# fenzbd-api decisions

- **Engine seam — `Backend` is an `async-trait` object (`Arc<dyn Backend>`) with semantic data types; all sabnzbd string formatting happens in the API crate.** The boxed future per call is negligible next to an HTTP request, and a dyn seam keeps the router non-generic and lets `FakeBackend` (feature `testing`) drive contract tests and UI development. Rarely used extras (notifier tests, orphans, nzbsearch, certs, backup, log) have "not supported" defaults.
- **History — read and written straight from `fenzbd-store` (via `spawn_blocking`); the backend supplies only post-processing items, the history revision and file deletion.** Matches "history comes from the store". History size totals come from the stats (as sabnzbd's BPSMeter sums), not from history rows.
- **Sessions — in memory only (no `sessions.sab`); logins do not survive a restart.** Only token hashes are kept, the 14 day idle / 90 day absolute expiry and credential-fingerprint invalidation are kept. Persisting them is a small store addition if wanted.
- **CSRF — the UI gets the api key injected into `index.html` (lead's UI contract) and calls `/api` with `apikey`, so the session-cookie + `X-SABnzbd-CSRF` path exists for compatibility but the token is not handed out by any endpoint.** `/logout` requires the token.
- **Login failure — HTTP 401 with the login form and message** (sabnzbd re-renders the page). Throttle is 5 failures per client IP, 300 s, 429 + `Retry-After`.
- **`inet_exposure` check with an unresolvable proxy chain — allowed when the call's level is within the exposure, denied (with the reason) otherwise.**
- **XFF trust — peers that are loopback or "local" are trusted when `verify_xff_header` is on** (there is no `xff_trusted_hosts` option in the config crate); the client is the right-most untrusted address.
- **`queue&name=pause|resume` — `nzo_ids` is always a list** (sabnzbd emits `false` when no ids were given).
- **`history` — `limit=0` with `history_limit=0` means unlimited** (sabnzbd's arithmetic returns no database rows in that corner).
- **Gzip of large bodies is not implemented**; `mode=showlog` returns what `Backend::log_file` provides (the backend scrubs secrets).
- **`browse` — adds a `..` parent entry; hidden entries are skipped unless `show_hidden_folders`; no Windows drive list.**
- **`mode=test_server` — hostname/connection/masked-password validation happens in the API crate; a masked password is replaced by the stored password of the named server.**
- **Embedded UI — `rust-embed` over `ui/` (read from disk in debug builds); `build.rs` creates the folder when absent. `mock.js` is excluded. Strict CSP `default-src 'self'; img-src 'self' data:`.**
- **Request bodies — authentication happens before large bodies are buffered.** `mode`/`apikey` (or cookie + CSRF token) are read from the query string first; only an authenticated `addfile`/`retry` may exceed the 1 MiB pre-auth cap (256 MiB). Clients that put the key only in the body are limited to 1 MiB. File fields above 8 MiB are spooled to a temp file (`AddSource::Spooled`); at most 64 fields, 64 KiB per text field. Malformed, truncated or over-limit bodies return 400/413.
- **Missing `ConnectInfo` fails closed** (peer treated as `0.0.0.0`, i.e. external). `serve()` always supplies it.
- **CSRF — `index.html` gets `<meta name="fenzbd-csrf">`** (HMAC of the session cookie, or the anonymous identity when login is bypassed); `X-SABnzbd-CSRF` plus the cookie authenticates `/api`, and `/logout` requires it.
- **`Backend::config()` returns `Arc<ConfigStore>`** so config writes run on the blocking pool; history archive/delete/purge/mark-completed go through `Backend` (defaults use the store) so the engine can coordinate with post-processing.
- **`X-Forwarded-Proto` is honoured only from a trusted proxy** (loopback or local peer with `verify_xff_header`).
