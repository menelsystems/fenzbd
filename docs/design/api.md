# HTTP API

fenzbd has two HTTP surfaces:

| Surface | Path | Who uses it | Contract |
|---|---|---|---|
| **Native API** | `<url_base>/api/v1/…` | the web UI, scripts, anything new | Ours. Resource-oriented JSON, described by OpenAPI 3.1, with a generated TypeScript client. |
| **SABnzbd shim** | `<url_base>/api?mode=…` | Sonarr, Radarr, Lidarr, Readarr, Prowlarr, Mylar3, LazyLibrarian | Only the calls those clients make, behaving as they expect. Nothing else. |

On 2026-12-12 we dropped the goal of being a drop-in SABnzbd replacement. The single `mode=`
endpoint isn't a good API to build a product on. We keep exactly enough of it for users to pick
"SABnzbd" as the download client in the *arr apps.

## Native API

### Conventions

- **Paths** are plural nouns, with ids in the path: `/api/v1/queue/{id}`. Actions that aren't
  CRUD are sub-resources that take `POST`: `/api/v1/history/{id}/retry`.
- **Bodies** are JSON (`application/json`), except NZB uploads, which are `multipart/form-data`.
  Request and response fields are `snake_case`.
- **Units:**
  - Bytes are integers.
  - Speeds are integer bytes per second (`*_bps`).
  - Times are Unix milliseconds (`*_at`, or `*_until` for deadlines).
  - Durations are integer seconds (`*_secs`).
  - No preformatted strings such as `"1.2 GB"`. Formatting is the client's job.
- **Enums** are lowercase strings: `"downloading"`, `"high"`.
- **Status codes:**
  - `200` with a body.
  - `201` on create, with the created resource.
  - `204` with no body.
  - `400` for an invalid request.
  - `401` when credentials are missing or wrong.
  - `403` outside `inet_exposure`.
  - `404` when the resource is unknown.
  - `409` for a conflict.
  - `422` when a value is valid JSON but not acceptable.
- **Errors** are always `{"error": {"code": "<machine_code>", "message": "<human text>"}}`.
- **Response fields are always present.** Absent values are `null`, never omitted.
- **Lists** that can grow without bound are paged with `?offset=&limit=`. They return
  `{"items": […], "total": n}`.
- **Auth** is any one of:
  - an `X-Api-Key` header,
  - the UI session cookie plus the CSRF token the page carries (`X-SABnzbd-CSRF` header),
  - when login is disabled, the anonymous CSRF token.

  `GET /api/v1/version` is open. The `apikey` query parameter is not accepted: keys don't
  belong in URLs.

### Single source of truth

1. Rust request and response types derive `serde` and `utoipa::ToSchema`. Handlers carry
   `#[utoipa::path]`, and routes are registered with `utoipa-axum`, so the spec can't miss a
   route.
2. `fenzbd_api::rest::openapi()` builds the document. The test `tests/openapi_export.rs`
   compares it with the committed `web/openapi.json` and fails when they differ. Run with
   `FENZBD_UPDATE_OPENAPI=1` to rewrite it.
3. In `web/`, `pnpm gen:api` runs `openapi-typescript` to produce
   `src/api/generated/schema.ts`. The UI calls the API through `openapi-fetch`, which is typed
   by that schema, and wraps calls in TanStack Query. `pnpm check` fails when the generated
   file is stale.

No API type is written by hand in TypeScript.

### Resources

| Method & path | Purpose |
|---|---|
| `GET /version` | App and API version (no auth). |
| `GET /status` | Global state: paused (and until when), speed, speed limit, disk space, quota, warning count. |
| `POST /status/pause` | Pause downloading; optional `{duration_secs}`. |
| `POST /status/resume` | Resume downloading. |
| `PUT /status/speed-limit` | `{bps}` or `{percent}`; `null` clears it. |
| `GET /overview` | Dashboard read model: speed history, servers, current job, pipeline, recent. |
| `GET /queue` | Paged jobs, with `?search=`. |
| `POST /queue` | Add NZB files (multipart) with options. Returns the created ids. |
| `POST /queue/url` | Add from a URL `{url, category?, priority?, post_processing?, name?, password?}`. |
| `GET /queue/{id}` | One job. |
| `PATCH /queue/{id}` | Change `name`, `password`, `category`, `priority`, `post_processing`, `script` or `paused`. |
| `DELETE /queue/{id}` | Remove; `?delete_files=true` also removes downloaded data. |
| `POST /queue/{id}/move` | `{position}`. |
| `POST /queue/bulk` | `{ids, action}` for pause, resume, delete, priority or category on many jobs. |
| `GET /queue/{id}/files` | Files of a job. |
| `GET /queue/{id}/articles` | Article map. |
| `GET /history` | Paged, with `?status=completed\|failed&search=`. |
| `DELETE /history/{id}` | Remove permanently; `?delete_files=true` also removes the files. SABnzbd's hidden "archive" has no native equivalent; the shim keeps it for *arr clients. |
| `DELETE /history` | Purge by `?status=`. |
| `POST /history/{id}/retry` | Retry a failed job. |
| `POST /history/retry-failed` | Retry every failed job. |
| `GET /warnings`, `DELETE /warnings` | Warnings held for the UI. |
| `GET /config`, `PATCH /config` | General settings: folders, post-processing switches, listener, credentials. |
| `GET /servers`, `POST /servers` | News servers. |
| `PUT /servers/{name}`, `DELETE /servers/{name}` | Edit or remove a server. |
| `POST /servers/test` | Test unsaved details. |
| `POST /servers/{name}/unblock` | Retry a server blocked after errors. |
| `GET /categories`, `POST /categories`, `PUT /categories/{name}`, `DELETE /categories/{name}` | Categories. |
| `GET /feeds`, `POST /feeds`, `PUT /feeds/{name}`, `DELETE /feeds/{name}`, `POST /feeds/{name}/run` | RSS feeds. |
| `GET /schedules`, `POST /schedules`, `DELETE /schedules/{id}` | Schedules. |
| `GET /notifications`, `PATCH /notifications`, `POST /notifications/test` | Notification settings. |
| `POST /api-key/rotate` | New API key. |
| `POST /system/restart`, `POST /system/shutdown` | Process control. |

The resources ship in steps:

1. The foundation, with `version`, `overview` and articles.
2. Status, queue and history.
3. Config, servers, categories, feeds, schedules and notifications.
4. Trimming `/api` down to the shim.

### Live updates

`GET /api/v1/events` is a server-sent event stream, so the UI doesn't poll:

- **`overview`** carries the full `Overview`. It's sent on connect and again whenever anything in it changes, checked once a second.
- **`articles`** carries the `ArticleMap` of the job downloading now, whenever it changes.
- **`queue`** means "refetch what you show". It carries `{"structural": true}` when jobs were added, removed, reordered or edited, and `{"structural": false}` when only download progress moved. Progress-only events are sent at most every 5 s.
- **`history`** carries `{}` and means "refetch what you show".
- A comment line every 15 s keeps idle connections open. The response sets `X-Accel-Buffering: no` so nginx doesn't hold events back.
- The stream ends when the server shuts down, so shutdown doesn't wait on open tabs.

The UI reads the stream with `fetch` rather than `EventSource`, so it sends the same auth headers as every other call. While the stream is down, queries fall back to polling every 5 s, and the client reconnects with backoff (1–30 s, reset only after a stream that delivered events). It treats 35 s without a byte as a stalled stream and reconnects. A hidden tab closes its stream and reconnects when shown again.

## SABnzbd shim

`GET|POST <url_base>/api` (and `//api`). Auth is the `apikey` query parameter, or
`ma_username`/`ma_password` when the key is empty. Responses are JSON. Errors are
`{"status": false, "error": "…"}`. The connection-test strings `API Key Incorrect` and
`API Key Required` are kept exactly.

| Call | Used by |
|---|---|
| `version` | all |
| `get_config` (`misc`, `categories`; sorting off; `history_retention_option: "all"`) | Servarr, Mylar, LazyLibrarian |
| `fullstatus&skip_dashboard=1` | Servarr |
| `addfile` (multipart field `name`), `addurl` (GET, POST query or form) | all |
| `queue` list, `queue&name=delete`, `queue&name=pause` | all |
| `history` list (with `nzo_ids`, `category`), `history&name=delete` | all |
| `get_cats`, `auth` | LazyLibrarian |

Quirks these clients rely on, all covered by tests in `crates/fenzbd-api/tests/arr.rs`:

- **Version:** reported as `4.5.0`.
- **Queue slots:**
  - `percentage` is an integer string.
  - `timeleft` is `H:MM:SS` or `D:H:MM:SS`.
  - `status` is one of SABnzbd's known values.
- **Adding jobs:** `nzo_ids` is non-empty on success.
- **`get_config`:**
  - `complete_dir` is absolute.
  - The `tv_categories` and `movie_categories` fields are arrays.
  - The full API key is included in `misc` (Mylar reads it).
- **History:** `storage` is the final path.

Every other `mode` returns `{"status": false, "error": "not supported"}`.
