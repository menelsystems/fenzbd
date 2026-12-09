# Dashboard API (`/fenzbd/v1`)

The SABnzbd `/api` stays exactly as it is, and every mutation the UI makes still goes through it
(`mode=pause`, `mode=queue&name=delete`, `mode=switch`, `mode=config&name=set_pause`,
`mode=unblock_server`, …). Data that SABnzbd has no API for lives under `<url_base>/fenzbd/v1/`.
These endpoints are read-only JSON (`Content-Type: application/json`).

**Auth:** the same as `/api` access level 2. Accepted credentials are `apikey` (query), an
`X-Api-Key` header, or a UI session cookie. Errors are `401 {"error":"..."}` and
`404 {"error":"..."}`. Field names are `snake_case`. Byte and size fields are integers in bytes,
times are Unix **milliseconds** (integers), and durations are integer seconds. Rust types derive
`serde::Serialize` and `ts_rs::TS`, and they are exported to `web/src/api/generated/`; a test fails
if the exported files are stale.

## `GET /fenzbd/v1/overview`

```ts
type Overview = {
  speed_bps: number;                 // current total download speed
  remaining_bytes: number;           // all non-paused queue jobs
  timeleft_secs: number | null;      // null when idle or paused
  today_bytes: number;               // downloaded since local midnight, all servers
  free_bytes: { incomplete: number; complete: number };
  paused: boolean;
  paused_until: number | null;       // ms; set when paused for a duration
  speed_limit_bps: number | null;    // null = no limit
  speed_history: SpeedHistory;
  servers: ServerLive[];
  current_job: CurrentJob | null;    // first job currently downloading
  pipeline: Pipeline;
  done_today: { completed: number; failed: number; repaired: number };
  recent: HistoryItem[];             // last 5 finished, newest first
};

type SpeedHistory = {
  interval_ms: number;               // 5000
  servers: { id: string; display_name: string }[];   // column order for `samples[].bps`
  samples: { t: number; bps: number[] }[];           // oldest first, up to 120 (10 min)
};

type ServerLive = {
  id: string;                        // config section name
  display_name: string;
  priority: number;
  optional: boolean;
  required: boolean;
  enabled: boolean;
  state: "active" | "idle" | "penalised" | "disabled";
  reason: string | null;             // e.g. "481 too many connections"; set when penalised
  retry_at: number | null;           // ms; set when penalised
  connections_busy: number;
  connections_total: number;
  bps: number;
  bytes_today: number;
  articles_today: number;            // articles tried today
  missing_today: number;             // of those, not found on this server
};

type CurrentJob = {
  nzo_id: string;
  name: string;
  category: string;
  size_bytes: number;
  file_count: number;
  article_count: number;
  articles_done: number;             // written or missing everywhere (settled)
  added_at: number;
};

type JobCard = {
  nzo_id: string;
  name: string;
  category: string;
  size_bytes: number;
  priority: "Force" | "Repair" | "High" | "Normal" | "Low" | "Paused";
  progress: number | null;           // 0..1
  eta_secs: number | null;
  detail: string | null;             // stage-specific, terse: "rebuilding 38 blocks", "7z · 14/17 files"
  waiting_until: number | null;      // ms; propagation delay
  paused: boolean;                   // paused jobs wait in `queued` until resumed
};

type Pipeline = {
  queued: JobCard[];                 // first 3 waiting jobs
  queued_total: number;
  downloading: JobCard[];
  repair: JobCard[];                 // QuickCheck, Verifying, Repairing
  unpack: JobCard[];                 // Extracting
  finishing: JobCard[];              // Moving, Running (sort + script)
};

type HistoryItem = {
  nzo_id: string;
  name: string;
  category: string;
  size_bytes: number;
  status: "Completed" | "Failed";
  fail_message: string;              // "" when completed
  repaired_blocks: number | null;    // from the Repair stage log, when repair happened
  storage: string;                   // final path relative to complete_dir when inside it, else absolute
  completed_at: number;
};
```

`speed_history.servers` lists every configured server (config order, including disabled ones) and
`ArticleMap.servers` the servers of the engine's current table (enabled ones, `idx` = state code
offset). Match them by `id`, not by position.

## `GET /fenzbd/v1/jobs/{nzo_id}/articles`

This is the article map for any queued job.

```ts
type ArticleMap = {
  nzo_id: string;
  article_count: number;
  servers: { idx: number; id: string; display_name: string }[];
  states: string;                    // base64 of one byte per article, in download order:
                                     // 0 waiting, 1 in flight, 2 missing on every server,
                                     // 3 done (server unknown, e.g. before a restart),
                                     // 4 + idx = delivered by servers[idx]
  counts: { waiting: number; in_flight: number; missing: number; done: number; by_server: number[] };
  repair: {
    missing_articles: number;
    blocks_needed: number;           // engine estimate (3 per missing article)
    blocks_available: number;        // recovery blocks in postponed par2 volumes
    volumes_postponed: number;
  };
  next: {
    archive: "rar" | "7z" | "zip" | null;
    archive_volumes: number;
    sort_target: string | null;      // eval of the matching sorter, relative to complete_dir
    script: string | null;
  };
};
```

## `GET /fenzbd/v1/version`

`{ "version": string, "api_version": 1 }`. This endpoint needs no auth, and the UI uses it to detect fenzbd.
