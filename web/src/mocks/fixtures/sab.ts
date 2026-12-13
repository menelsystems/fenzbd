/* Canned queue, history and config data for `pnpm dev` and tests. */
import type { ConfigItem, HistoryEntry, JobFileItem, QueueJob, QueuePage } from "~/api/types";
import { CURRENT_ID } from "./dashboard";

const MIB = 1024 * 1024;
const GIB = 1024 * MIB;
const MINUTE_MS = 60_000;

function job(position: number, partial: Partial<QueueJob> & Pick<QueueJob, "id" | "name">): QueueJob {
  return {
    position,
    state: "queued",
    priority: "normal",
    category: "tv",
    post_processing: "delete",
    script: null,
    password: null,
    labels: [],
    size_bytes: Math.round(2334 * MIB),
    remaining_bytes: Math.round(2334 * MIB),
    missing_bytes: 0,
    eta_secs: null,
    added_at: 1_765_000_000_000,
    posted_at: 1_764_700_000_000,
    direct_unpack: null,
    ...partial,
  };
}

export function queueJobs(): QueueJob[] {
  return [
    job(0, {
      id: CURRENT_ID,
      name: "Saltmarsh.S01E04.1080p.WEB.h264-KESTREL",
      state: "downloading",
      size_bytes: Math.round(2365.44 * MIB),
      remaining_bytes: 615 * MIB,
      eta_secs: 72,
    }),
    job(1, {
      id: "SABnzbd_nzo_fjordline",
      name: "Fjordline.2019.2160p.UHD.BluRay.x265-ORCA",
      category: "movies",
      priority: "high",
      size_bytes: Math.round(18.6 * GIB),
      remaining_bytes: Math.round(18.6 * GIB),
    }),
    job(2, {
      id: "SABnzbd_nzo_saltmarsh05",
      name: "Saltmarsh.S01E05.1080p.WEB.h264-KESTREL",
      state: "propagating",
    }),
    job(3, {
      id: "SABnzbd_nzo_tern",
      name: "Arctic.Tern.Migration.2022.1080p.BluRay.x264-SKUA",
      category: "docs",
      size_bytes: Math.round(7.9 * GIB),
      remaining_bytes: Math.round(7.9 * GIB),
    }),
    job(4, {
      id: "SABnzbd_nzo_reed",
      name: "Reed.Beds.S02E01.720p.WEB.h264-BITTERN",
      state: "paused",
      labels: ["DUPLICATE"],
    }),
    job(5, {
      id: "SABnzbd_nzo_estuary",
      name: "Estuary.Sounds.2021.FLAC-CURLEW",
      category: "audio",
      priority: "low",
      size_bytes: 412 * MIB,
      remaining_bytes: 412 * MIB,
    }),
  ];
}

/** A queue page; positions follow the order given. */
export function queuePage(jobs: QueueJob[]): QueuePage {
  return {
    items: jobs.map((item, position) => ({ ...item, position })),
    total: jobs.length,
    queue_size: jobs.length,
  };
}

const HISTORY_NAMES = [
  ["Saltmarsh.S01E03.1080p.WEB.h264-KESTREL", "tv", "completed"],
  ["Northern.Rail.Documentary.2023.720p.WEB-PLOVER", "docs", "completed"],
  ["Quiet.Orchard.S02E01.2160p.WEB.h265-STARLING", "tv", "failed"],
  ["Copperfield.Live.2022.FLAC-HERON", "audio", "completed"],
  ["Harbour.Lights.S03E08.720p.HDTV.x264-WREN", "tv", "completed"],
  ["Saltmarsh.S01E02.1080p.WEB.h264-KESTREL", "tv", "completed"],
  ["Kelp.Forest.2020.2160p.WEB.h265-OTTER", "movies", "completed"],
  ["Saltmarsh.S01E01.1080p.WEB.h264-KESTREL", "tv", "completed"],
] as const;

export function historyEntries(now: number): HistoryEntry[] {
  return HISTORY_NAMES.map(([name, category, state], index) => ({
    id: `SABnzbd_nzo_hist${index}`,
    name,
    state,
    action: null,
    category,
    size_bytes: 2 * GIB,
    downloaded_bytes: 2 * GIB,
    completed_at: now - (index + 1) * 25 * MINUTE_MS,
    download_secs: 400 + index * 37,
    postprocessing_secs: 30 + index * 4,
    storage: state === "failed" ? "" : `/downloads/complete/${category}/${name}`,
    path: `/downloads/incomplete/${name}`,
    fail_message: state === "failed" ? "412 articles missing on every server" : "",
    stages:
      state === "failed"
        ? [{ name: "Download", lines: ["412 articles were missing"] }]
        : [
            { name: "Download", lines: [`Downloaded in ${7 + index} min at an average of 44.1 MB/s`] },
            { name: "Repair", lines: ["[sample.par2] Quick Check OK"] },
            { name: "Unpack", lines: ["Unpacked 1 files/folders in 12 seconds"] },
          ],
    script_line: "",
    url: null,
    retryable: state === "failed",
  }));
}

export function jobFiles(): JobFileItem[] {
  return Array.from({ length: 6 }, (_, index) => ({
    id: `SABnzbd_nzf_${index}`,
    name: `saltmarsh.s01e04.part${String(index + 1).padStart(2, "0")}.rar`,
    size_bytes: Math.round(68.8 * MIB),
    remaining_bytes: index < 4 ? 0 : Math.round(48.2 * MIB),
    state: index < 4 ? "finished" : "active",
    par2_set: null,
  }));
}

export const CONFIG: Record<string, ConfigItem | ConfigItem[]> = {
  misc: {
    download_dir: "/downloads/incomplete",
    complete_dir: "/downloads/complete",
    dirscan_dir: "",
    script_dir: "/scripts",
    bandwidth_max: "",
    cache_limit: "1G",
    history_retention: "",
    host: "0.0.0.0",
    port: 8080,
    url_base: "",
    username: "",
    password: "",
    enable_unrar: 1,
    enable_7zip: 1,
    direct_unpack: 0,
    pause_on_post_processing: 0,
    email_server: "",
    email_to: [],
    email_from: "",
    email_account: "",
    email_pwd: "",
    email_endjob: 0,
    email_full: 0,
    email_rss: 0,
    schedlines: ["1 0 1 1234567 pause", "1 30 6 1234567 resume"],
  },
  servers: [
    {
      name: "provider-a",
      displayname: "Provider A",
      host: "news.provider-a.example",
      port: 563,
      connections: 50,
      ssl: 1,
      ssl_verify: 2,
      priority: 0,
      enable: 1,
      optional: 0,
      required: 0,
      timeout: 60,
      retention: 0,
      username: "me",
      password: "**********",
      notes: "",
    },
    {
      name: "provider-b",
      displayname: "Provider B",
      host: "block.provider-b.example",
      port: 563,
      connections: 20,
      ssl: 1,
      ssl_verify: 2,
      priority: 1,
      enable: 1,
      optional: 0,
      required: 0,
      timeout: 60,
      retention: 0,
      username: "me",
      password: "**********",
      notes: "",
    },
    {
      name: "provider-c",
      displayname: "Provider C",
      host: "news.provider-c.example",
      port: 563,
      connections: 10,
      ssl: 1,
      ssl_verify: 2,
      priority: 2,
      enable: 1,
      optional: 1,
      required: 0,
      timeout: 60,
      retention: 0,
      username: "me",
      password: "**********",
      notes: "",
    },
  ],
  categories: [
    { name: "*", order: 0, pp: "3", script: "None", dir: "", newzbin: "", priority: 0 },
    { name: "movies", order: 1, pp: "", script: "Default", dir: "movies", newzbin: "", priority: -100 },
    { name: "tv", order: 2, pp: "", script: "notify-plex.sh", dir: "tv", newzbin: "", priority: -100 },
    { name: "audio", order: 3, pp: "", script: "Default", dir: "music", newzbin: "", priority: -100 },
    { name: "docs", order: 4, pp: "", script: "Default", dir: "docs", newzbin: "", priority: -100 },
  ],
  rss: [],
  ncenter: { ncenter_enable: 0, ncenter_cats: ["*"], ncenter_prio_complete: 1, ncenter_prio_failed: 1 },
  pushover: {
    pushover_enable: 0,
    pushover_token: "",
    pushover_userkey: "",
    pushover_device: "",
    pushover_prio_complete: 1,
  },
};
