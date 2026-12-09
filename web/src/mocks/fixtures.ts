/* Canned data for `pnpm dev` and tests, shaped like the design mock. */
import type {
  ArticleMap,
  ConfigItem,
  History,
  HistorySlot,
  JobFile,
  Overview,
  Queue,
  QueueSlot,
  ServerLive,
} from "~/api/types";

const MIB = 1024 * 1024;
const GIB = 1024 * MIB;
const MINUTE_MS = 60_000;

function prng(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state * 16_807) % 2_147_483_647;
    return state / 2_147_483_647;
  };
}

export const ARTICLE_COUNT = 1600;
const DONE = 1184;
const IN_FLIGHT = 24;
const MISSING_AT = new Set([418, 419, 420, 777, 1032, 1033, 1101]);

export function articleStates(): Uint8Array {
  const rnd = prng(11);
  const states = new Uint8Array(ARTICLE_COUNT);
  for (let index = 0; index < ARTICLE_COUNT; index += 1) {
    if (index >= DONE + IN_FLIGHT) {
      states[index] = 0;
    } else if (index >= DONE) {
      states[index] = 1;
    } else if (MISSING_AT.has(index)) {
      states[index] = 2;
    } else {
      const burst = (index > 310 && index < 352) || (index > 905 && index < 941);
      states[index] = (burst ? rnd() < 0.85 : rnd() < 0.02) ? 5 : 4;
    }
  }
  return states;
}

function toBase64(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) {
    binary += String.fromCodePoint(byte);
  }
  return btoa(binary);
}

export function articleMap(nzoId: string): ArticleMap {
  const states = articleStates();
  const count = (value: number) => states.filter((state) => state === value).length;
  const missing = count(2);
  return {
    nzo_id: nzoId,
    article_count: ARTICLE_COUNT,
    servers: [
      { idx: 0, id: "provider-a", display_name: "Provider A" },
      { idx: 1, id: "provider-b", display_name: "Provider B" },
    ],
    states: toBase64(states),
    counts: { waiting: count(0), in_flight: count(1), missing, done: count(3), by_server: [count(4), count(5)] },
    repair: { missing_articles: missing, blocks_needed: missing * 3, blocks_available: 63, volumes_postponed: 4 },
    next: { archive: "rar", archive_volumes: 12, sort_target: "tv/Saltmarsh/Season 1/", script: "notify-plex.sh" },
  };
}

function speedSamples(now: number): Overview["speed_history"]["samples"] {
  const rnd = prng(7);
  return Array.from({ length: 120 }, (_, index) => {
    const primary = 40 + 4 * Math.sin(index / 6) + 2.5 * Math.sin(index / 2.3) + rnd() * 2;
    const backup = index > 68 && index < 98 ? 6 + rnd() * 3 : rnd() * 0.5;
    return { t: now - (119 - index) * 5000, bps: [primary * MIB, backup * MIB, 0] };
  });
}

function server(partial: Partial<ServerLive> & Pick<ServerLive, "id" | "display_name">): ServerLive {
  return {
    priority: 0,
    optional: false,
    required: false,
    enabled: true,
    state: "active",
    reason: null,
    retry_at: null,
    connections_busy: 0,
    connections_total: 0,
    bps: 0,
    bytes_today: 0,
    articles_today: 0,
    missing_today: 0,
    ...partial,
  };
}

export const CURRENT_ID = "SABnzbd_nzo_saltmarsh04";

export function overview(now: number, paused = false): Overview {
  return {
    speed_bps: paused ? 0 : 47.7 * MIB,
    remaining_bytes: 23.4 * GIB,
    timeleft_secs: paused ? null : 486,
    today_bytes: 312 * GIB,
    free_bytes: { incomplete: 1.9 * 1024 * GIB, complete: 1.82 * 1024 * GIB },
    paused,
    paused_until: null,
    speed_limit_bps: null,
    speed_history: {
      interval_ms: 5000,
      servers: [
        { id: "provider-a", display_name: "Provider A" },
        { id: "provider-b", display_name: "Provider B" },
        { id: "provider-c", display_name: "Provider C" },
      ],
      samples: speedSamples(now),
    },
    servers: [
      server({
        id: "provider-a",
        display_name: "Provider A",
        connections_busy: 48,
        connections_total: 50,
        bps: 44.6 * MIB,
        bytes_today: 286 * GIB,
        articles_today: 410_000,
        missing_today: 2870,
      }),
      server({
        id: "provider-b",
        display_name: "Provider B",
        priority: 1,
        connections_busy: 8,
        connections_total: 20,
        bps: 3.1 * MIB,
        bytes_today: 24 * GIB,
        articles_today: 3100,
        missing_today: 31,
      }),
      server({
        id: "provider-c",
        display_name: "Provider C",
        priority: 2,
        optional: true,
        state: "penalised",
        reason: "481 too many connections",
        retry_at: now + 6 * MINUTE_MS,
        connections_total: 10,
      }),
    ],
    current_job: {
      nzo_id: CURRENT_ID,
      name: "Saltmarsh.S01E04.1080p.WEB.h264-KESTREL",
      category: "tv",
      size_bytes: 2.31 * GIB,
      file_count: 34,
      article_count: ARTICLE_COUNT,
      articles_done: DONE,
      added_at: now - 4 * MINUTE_MS,
    },
    pipeline: {
      queued: [
        {
          nzo_id: "SABnzbd_nzo_fjordline",
          name: "Fjordline.2019.2160p.UHD.BluRay.x265-ORCA",
          category: "movies",
          size_bytes: 18.6 * GIB,
          priority: "High",
          progress: null,
          eta_secs: null,
          detail: null,
          waiting_until: null,
        },
        {
          nzo_id: "SABnzbd_nzo_saltmarsh05",
          name: "Saltmarsh.S01E05.1080p.WEB.h264-KESTREL",
          category: "tv",
          size_bytes: 2.28 * GIB,
          priority: "Normal",
          progress: null,
          eta_secs: null,
          detail: null,
          waiting_until: now + 41 * MINUTE_MS,
        },
      ],
      queued_total: 5,
      downloading: [
        {
          nzo_id: CURRENT_ID,
          name: "Saltmarsh.S01E04.1080p.WEB.h264-KESTREL",
          category: "tv",
          size_bytes: 2.31 * GIB,
          priority: "Normal",
          progress: 0.74,
          eta_secs: 72,
          detail: null,
          waiting_until: null,
        },
      ],
      repair: [
        {
          nzo_id: "SABnzbd_nzo_harbour09",
          name: "Harbour.Lights.S03E09.720p.HDTV.x264-WREN",
          category: "tv",
          size_bytes: 1.04 * GIB,
          priority: "Normal",
          progress: 0.45,
          eta_secs: null,
          detail: "rebuilding 38 blocks",
          waiting_until: null,
        },
      ],
      unpack: [
        {
          nzo_id: "SABnzbd_nzo_lowtide",
          name: "Low.Tide.Sessions.2024.FLAC-HERON",
          category: "audio",
          size_bytes: 612 * MIB,
          priority: "Normal",
          progress: 0.8,
          eta_secs: null,
          detail: "7z · 14/17 files",
          waiting_until: null,
        },
      ],
      finishing: [],
    },
    done_today: { completed: 36, failed: 2, repaired: 11 },
    recent: [
      {
        nzo_id: "SABnzbd_nzo_h1",
        name: "Saltmarsh.S01E03.1080p.WEB.h264-KESTREL",
        category: "tv",
        size_bytes: 2.3 * GIB,
        status: "Completed",
        fail_message: "",
        repaired_blocks: 9,
        storage: "tv/Saltmarsh/Season 1/",
        completed_at: now - 12 * MINUTE_MS,
      },
      {
        nzo_id: "SABnzbd_nzo_h2",
        name: "Northern.Rail.Documentary.2023.720p.WEB-PLOVER",
        category: "docs",
        size_bytes: 1.12 * GIB,
        status: "Completed",
        fail_message: "",
        repaired_blocks: null,
        storage: "docs/Northern Rail Documentary (2023)/",
        completed_at: now - 40 * MINUTE_MS,
      },
      {
        nzo_id: "SABnzbd_nzo_h3",
        name: "Quiet.Orchard.S02E01.2160p.WEB.h265-STARLING",
        category: "tv",
        size_bytes: 6.84 * GIB,
        status: "Failed",
        fail_message: "412 articles missing on every server",
        repaired_blocks: null,
        storage: "/downloads/incomplete/_FAILED_Quiet.Orchard.S02E01/",
        completed_at: now - 95 * MINUTE_MS,
      },
      {
        nzo_id: "SABnzbd_nzo_h4",
        name: "Copperfield.Live.2022.FLAC-HERON",
        category: "audio",
        size_bytes: 612 * MIB,
        status: "Completed",
        fail_message: "",
        repaired_blocks: null,
        storage: "music/Copperfield Live (2022)/",
        completed_at: now - 130 * MINUTE_MS,
      },
      {
        nzo_id: "SABnzbd_nzo_h5",
        name: "Harbour.Lights.S03E08.720p.HDTV.x264-WREN",
        category: "tv",
        size_bytes: 1.04 * GIB,
        status: "Completed",
        fail_message: "",
        repaired_blocks: null,
        storage: "tv/Harbour Lights/Season 3/",
        completed_at: now - 180 * MINUTE_MS,
      },
    ],
  };
}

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
    slot(1, { nzo_id: "SABnzbd_nzo_fjordline", filename: "Fjordline.2019.2160p.UHD.BluRay.x265-ORCA", cat: "movies", priority: "High", mb: "19046.40", mbleft: "19046.40", size: "18.6 GB", sizeleft: "18.6 GB" }),
    slot(2, { nzo_id: "SABnzbd_nzo_saltmarsh05", filename: "Saltmarsh.S01E05.1080p.WEB.h264-KESTREL", status: "Propagating" }),
    slot(3, { nzo_id: "SABnzbd_nzo_tern", filename: "Arctic.Tern.Migration.2022.1080p.BluRay.x264-SKUA", cat: "docs", mb: "8130.00", mbleft: "8130.00", size: "7.9 GB", sizeleft: "7.9 GB" }),
    slot(4, { nzo_id: "SABnzbd_nzo_reed", filename: "Reed.Beds.S02E01.720p.WEB.h264-BITTERN", status: "Paused", labels: ["DUPLICATE"] }),
    slot(5, { nzo_id: "SABnzbd_nzo_estuary", filename: "Estuary.Sounds.2021.FLAC-CURLEW", cat: "audio", priority: "Low", mb: "412.00", mbleft: "412.00", size: "412 MB", sizeleft: "412 MB" }),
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
    { name: "provider-a", displayname: "Provider A", host: "news.provider-a.example", port: 563, connections: 50, ssl: 1, ssl_verify: 2, priority: 0, enable: 1, optional: 0, required: 0, timeout: 60, retention: 0, username: "me", password: "**********", notes: "" },
    { name: "provider-b", displayname: "Provider B", host: "block.provider-b.example", port: 563, connections: 20, ssl: 1, ssl_verify: 2, priority: 1, enable: 1, optional: 0, required: 0, timeout: 60, retention: 0, username: "me", password: "**********", notes: "" },
    { name: "provider-c", displayname: "Provider C", host: "news.provider-c.example", port: 563, connections: 10, ssl: 1, ssl_verify: 2, priority: 2, enable: 1, optional: 1, required: 0, timeout: 60, retention: 0, username: "me", password: "**********", notes: "" },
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
  pushover: { pushover_enable: 0, pushover_token: "", pushover_userkey: "", pushover_device: "", pushover_prio_complete: 1 },
};
