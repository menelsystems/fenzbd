/*
 * Types for `/fenzbd/v1` exactly as specified in docs/design/dashboard-api.md, plus the
 * subset of the SABnzbd `/api` shapes the UI reads (docs/spec/api.md). The `/fenzbd/v1`
 * types will be replaced by the ts-rs output in `./generated/`.
 */

// ---- /fenzbd/v1 ------------------------------------------------------------------------

export type Overview = {
  speed_bps: number;
  remaining_bytes: number;
  timeleft_secs: number | null;
  today_bytes: number;
  free_bytes: { incomplete: number; complete: number };
  paused: boolean;
  paused_until: number | null;
  speed_limit_bps: number | null;
  speed_history: SpeedHistory;
  servers: ServerLive[];
  current_job: CurrentJob | null;
  pipeline: Pipeline;
  done_today: { completed: number; failed: number; repaired: number };
  recent: HistoryItem[];
};

export type SpeedHistory = {
  interval_ms: number;
  servers: { id: string; display_name: string }[];
  samples: { t: number; bps: number[] }[];
};

export type ServerState = "active" | "idle" | "penalised" | "disabled";

export type ServerLive = {
  id: string;
  display_name: string;
  priority: number;
  optional: boolean;
  required: boolean;
  enabled: boolean;
  state: ServerState;
  reason: string | null;
  retry_at: number | null;
  connections_busy: number;
  connections_total: number;
  bps: number;
  bytes_today: number;
  articles_today: number;
  missing_today: number;
};

export type CurrentJob = {
  nzo_id: string;
  name: string;
  category: string;
  size_bytes: number;
  file_count: number;
  article_count: number;
  articles_done: number;
  added_at: number;
};

export type PriorityName = "Force" | "Repair" | "High" | "Normal" | "Low" | "Paused";

export type JobCard = {
  nzo_id: string;
  name: string;
  category: string;
  size_bytes: number;
  priority: PriorityName;
  progress: number | null;
  eta_secs: number | null;
  detail: string | null;
  waiting_until: number | null;
};

export type Pipeline = {
  queued: JobCard[];
  queued_total: number;
  downloading: JobCard[];
  repair: JobCard[];
  unpack: JobCard[];
  finishing: JobCard[];
};

export type HistoryItem = {
  nzo_id: string;
  name: string;
  category: string;
  size_bytes: number;
  status: "Completed" | "Failed";
  fail_message: string;
  repaired_blocks: number | null;
  storage: string;
  completed_at: number;
};

export type ArticleMap = {
  nzo_id: string;
  article_count: number;
  servers: { idx: number; id: string; display_name: string }[];
  states: string;
  counts: {
    waiting: number;
    in_flight: number;
    missing: number;
    done: number;
    by_server: number[];
  };
  repair: {
    missing_articles: number;
    blocks_needed: number;
    blocks_available: number;
    volumes_postponed: number;
  };
  next: {
    archive: "rar" | "7z" | "zip" | null;
    archive_volumes: number;
    sort_target: string | null;
    script: string | null;
  };
};

export type Version = { version: string; api_version: number };

// ---- SABnzbd /api ------------------------------------------------------------------------

export type QueueSlot = {
  index: number;
  nzo_id: string;
  unpackopts: string;
  priority: string | number;
  script: string;
  filename: string;
  labels: string[];
  password: string;
  cat: string;
  mbleft: string;
  mb: string;
  size: string;
  sizeleft: string;
  percentage: string;
  mbmissing: string;
  direct_unpack: string | null;
  status: string;
  timeleft: string;
  avg_age: string;
  time_added: number;
};

export type Queue = {
  version: string;
  paused: boolean;
  pause_int: string;
  diskspace1: string;
  diskspace2: string;
  speedlimit: string;
  speedlimit_abs: string;
  kbpersec: string;
  speed: string;
  mbleft: string;
  mb: string;
  sizeleft: string;
  size: string;
  noofslots_total: number;
  status: string;
  timeleft: string;
  noofslots: number;
  start: number;
  limit: number;
  slots: QueueSlot[];
};

export type StageLog = { name: string; actions: string[] };

export type HistorySlot = {
  completed: number;
  name: string;
  nzb_name: string;
  category: string;
  pp: string;
  script: string;
  status: string;
  nzo_id: string;
  storage: string;
  path: string;
  download_time: number;
  postproc_time: number;
  stage_log: StageLog[];
  downloaded: number;
  fail_message: string;
  bytes: number;
  archive: boolean;
  time_added: number;
  size: string;
  action_line: string;
  loaded: boolean;
  retry: boolean;
};

export type History = {
  slots: HistorySlot[];
  noofslots: number;
  ppslots: number;
  day_size: string;
  week_size: string;
  month_size: string;
  total_size: string;
  last_history_update: number;
};

export type JobFile = {
  filename: string;
  mbleft: string;
  mb: string;
  bytes: string;
  age: string;
  nzf_id: string;
  status: "finished" | "active" | "queued";
  set?: string;
};

export type ConfigValue = string | number | boolean | string[] | number[];
export type ConfigItem = Record<string, ConfigValue>;
export type ConfigTree = Record<string, ConfigItem | ConfigItem[]>;

export type ServerConfig = {
  name: string;
  displayname: string;
  host: string;
  port: number;
  timeout: number;
  username: string;
  password: string;
  connections: number;
  ssl: boolean | number;
  ssl_verify: number;
  enable: boolean | number;
  required: boolean | number;
  optional: boolean | number;
  retention: number;
  priority: number;
  notes: string;
};

export type TestResult = { result: boolean; message: string };

export type StatusServer = {
  servername: string;
  serveractive: boolean;
  serveractiveconn: number;
  servertotalconn: number;
  serverpriority: number;
  serveroptional: boolean;
  servererror: string;
  serverbps: string;
};

export type FullStatus = {
  servers: StatusServer[];
  completedir: string;
  downloaddir: string;
};

export type ServerStats = {
  total: number;
  day: number;
  servers: Record<
    string,
    {
      day: number;
      total: number;
      articles_tried?: Record<string, number>;
      articles_failed?: Record<string, number>;
    }
  >;
};
