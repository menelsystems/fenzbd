/* Canned SABnzbd /api data for `pnpm dev` and tests. */
import type { ConfigItem, History, HistorySlot, JobFile, Queue, QueueSlot } from "~/api/types";
import { CURRENT_ID } from "./dashboard";

const MIB = 1024 * 1024;
const GIB = 1024 * MIB;
const MINUTE_MS = 60_000;

function slot(index: number, partial: Partial<QueueSlot> & Pick<QueueSlot, "nzo_id" | "filename">): QueueSlot {
  return {
    index,
    unpackopts: "3",
    priority: "Normal",
    script: "None",
    labels: [],
    password: "",
    cat: "tv",
    mbleft: "2334.00",
    mb: "2334.00",
    size: "2.3 GB",
    sizeleft: "2.3 GB",
    percentage: "0",
    mbmissing: "0.00",
    direct_unpack: null,
    status: "Queued",
    timeleft: "0:00:00",
    avg_age: "3d",
    time_added: 1_765_000_000,
    ...partial,
  };
}

export function queueSlots(): QueueSlot[] {
  return [
    slot(0, {
      nzo_id: CURRENT_ID,
      filename: "Saltmarsh.S01E04.1080p.WEB.h264-KESTREL",
      status: "Downloading",
      mb: "2365.44",
      mbleft: "615.00",
      sizeleft: "615 MB",
      percentage: "74",
      timeleft: "0:01:12",
    }),
    slot(1, {
      nzo_id: "SABnzbd_nzo_fjordline",
      filename: "Fjordline.2019.2160p.UHD.BluRay.x265-ORCA",
      cat: "movies",
      priority: "High",
      mb: "19046.40",
      mbleft: "19046.40",
      size: "18.6 GB",
      sizeleft: "18.6 GB",
    }),
    slot(2, {
      nzo_id: "SABnzbd_nzo_saltmarsh05",
      filename: "Saltmarsh.S01E05.1080p.WEB.h264-KESTREL",
      status: "Propagating",
    }),
    slot(3, {
      nzo_id: "SABnzbd_nzo_tern",
      filename: "Arctic.Tern.Migration.2022.1080p.BluRay.x264-SKUA",
      cat: "docs",
      mb: "8130.00",
      mbleft: "8130.00",
      size: "7.9 GB",
      sizeleft: "7.9 GB",
    }),
    slot(4, {
      nzo_id: "SABnzbd_nzo_reed",
      filename: "Reed.Beds.S02E01.720p.WEB.h264-BITTERN",
      status: "Paused",
      labels: ["DUPLICATE"],
    }),
    slot(5, {
      nzo_id: "SABnzbd_nzo_estuary",
      filename: "Estuary.Sounds.2021.FLAC-CURLEW",
      cat: "audio",
      priority: "Low",
      mb: "412.00",
      mbleft: "412.00",
      size: "412 MB",
      sizeleft: "412 MB",
    }),
  ];
}

export function queue(slots: QueueSlot[], paused: boolean): Queue {
  return {
    version: "4.5.0",
    paused,
    pause_int: "0",
    diskspace1: "1945.60",
    diskspace2: "1863.68",
    speedlimit: "0",
    speedlimit_abs: "0",
    kbpersec: paused ? "0.00" : "48844.80",
    speed: paused ? "0" : "47.7 M",
    mbleft: "23961.60",
    mb: "33000.00",
    sizeleft: "23.4 GB",
    size: "32.2 GB",
    noofslots_total: slots.length,
    status: paused ? "Paused" : "Downloading",
    timeleft: "0:08:06",
    noofslots: slots.length,
    start: 0,
    limit: 0,
    slots: slots.map((item, index) => ({ ...item, index })),
  };
}

const HISTORY_NAMES = [
  ["Saltmarsh.S01E03.1080p.WEB.h264-KESTREL", "tv", "Completed"],
  ["Northern.Rail.Documentary.2023.720p.WEB-PLOVER", "docs", "Completed"],
  ["Quiet.Orchard.S02E01.2160p.WEB.h265-STARLING", "tv", "Failed"],
  ["Copperfield.Live.2022.FLAC-HERON", "audio", "Completed"],
  ["Harbour.Lights.S03E08.720p.HDTV.x264-WREN", "tv", "Completed"],
  ["Saltmarsh.S01E02.1080p.WEB.h264-KESTREL", "tv", "Completed"],
  ["Kelp.Forest.2020.2160p.WEB.h265-OTTER", "movies", "Completed"],
  ["Saltmarsh.S01E01.1080p.WEB.h264-KESTREL", "tv", "Completed"],
] as const;

export function historySlots(now: number): HistorySlot[] {
  return HISTORY_NAMES.map(([name, category, status], index) => ({
    completed: Math.floor((now - (index + 1) * 25 * MINUTE_MS) / 1000),
    name,
    nzb_name: `${name}.nzb`,
    category,
    pp: "D",
    script: "None",
    status,
    nzo_id: `SABnzbd_nzo_hist${index}`,
    storage: status === "Failed" ? "" : `/downloads/complete/${category}/${name}`,
    path: `/downloads/incomplete/${name}`,
    download_time: 400 + index * 37,
    postproc_time: 30 + index * 4,
    stage_log:
      status === "Failed"
        ? [{ name: "Download", actions: ["412 articles were missing"] }]
        : [
            { name: "Download", actions: [`Downloaded in ${7 + index} min at an average of 44.1 MB/s`] },
            { name: "Repair", actions: ["[sample.par2] Quick Check OK"] },
            { name: "Unpack", actions: ["Unpacked 1 files/folders in 12 seconds"] },
          ],
    downloaded: 2 * GIB,
    fail_message: status === "Failed" ? "412 articles missing on every server" : "",
    bytes: 2 * GIB,
    archive: false,
    time_added: Math.floor((now - (index + 2) * 25 * MINUTE_MS) / 1000),
    size: "2.0 GB",
    action_line: "",
    loaded: false,
    retry: status === "Failed",
  }));
}

export function history(slots: HistorySlot[]): History {
  return {
    slots,
    noofslots: slots.length,
    ppslots: 0,
    day_size: "312 G",
    week_size: "1.2 T",
    month_size: "4.1 T",
    total_size: "38.2 T",
    last_history_update: 1,
  };
}

export function jobFiles(): JobFile[] {
  return Array.from({ length: 6 }, (_, index) => ({
    filename: `saltmarsh.s01e04.part${String(index + 1).padStart(2, "0")}.rar`,
    mbleft: index < 4 ? "0.00" : "48.20",
    mb: "68.80",
    bytes: "72142438.40",
    age: "3d",
    nzf_id: `SABnzbd_nzf_${index}`,
    status: index < 4 ? "finished" : "active",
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
