/*
 * Native API types are aliases into the schema generated from `web/openapi.json` (never edited
 * by hand). The SABnzbd `/api` shapes the UI still reads are declared below until those screens
 * move to the native API.
 */

import type { components } from "./generated/schema";

type Schemas = components["schemas"];

export type ArchiveKind = Schemas["ArchiveKind"];
export type ArticleCounts = Schemas["ArticleCounts"];
export type ArticleMap = Schemas["ArticleMap"];
export type ArticleServer = Schemas["ArticleServer"];
export type CurrentJob = Schemas["CurrentJob"];
export type DoneToday = Schemas["DoneToday"];
export type FreeBytes = Schemas["FreeBytes"];
export type HistoryItem = Schemas["HistoryItem"];
export type HistoryStatus = Schemas["HistoryStatus"];
export type JobCard = Schemas["JobCard"];
export type JobPriority = Schemas["JobPriority"];
export type NextSteps = Schemas["NextSteps"];
export type Overview = Schemas["Overview"];
export type Pipeline = Schemas["Pipeline"];
export type RepairOutlook = Schemas["RepairOutlook"];
export type ServerLive = Schemas["ServerLive"];
export type ServerLiveState = Schemas["ServerLiveState"];
export type SpeedHistory = Schemas["SpeedHistory"];
export type Progress = Schemas["Progress"];
export type SpeedSample = Schemas["SpeedSample"];
export type SpeedServer = Schemas["SpeedServer"];
export type VersionInfo = Schemas["VersionInfo"];

// Native API resources.
export type QueueJob = Schemas["Job"];
export type QueuePage = Schemas["QueuePage"];
export type JobState = Schemas["JobState"];
export type JobPriorityValue = Schemas["JobPriorityValue"];
export type PostProcessingValue = Schemas["PostProcessingValue"];
export type JobFileItem = Schemas["JobFileItem"];
export type HistoryEntry = Schemas["HistoryEntry"];
export type HistoryPage = Schemas["HistoryPage"];
export type Status = Schemas["Status"];
export type SpeedLimitValue = Schemas["SpeedLimitValue"];
export type AddOptions = Schemas["AddOptions"];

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
