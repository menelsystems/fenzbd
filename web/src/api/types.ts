/*
 * `/fenzbd/v1` types come from the ts-rs output in `./generated` (never edited by hand); the
 * SABnzbd `/api` shapes the UI reads (docs/spec/api.md) are declared here.
 */

export type {
  ArchiveKind,
  ArticleCounts,
  ArticleMap,
  ArticleServer,
  CurrentJob,
  DoneToday,
  FreeBytes,
  HistoryItem,
  HistoryStatus,
  JobCard,
  JobPriority,
  NextSteps,
  Overview,
  Pipeline,
  RepairOutlook,
  ServerLive,
  ServerLiveState,
  SpeedHistory,
  SpeedSample,
  SpeedServer,
  VersionInfo,
} from "./generated";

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
