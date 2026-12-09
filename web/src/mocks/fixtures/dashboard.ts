/* Canned /fenzbd/v1 data for `pnpm dev` and tests, shaped like the design mock. */
import type { ArticleMap, Overview, ServerLive } from "~/api/types";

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

export const CURRENT_ID = "SABnzbd_nzo_saltmarsh04";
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

function liveServers(now: number): ServerLive[] {
  return [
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
  ];
}

function pipeline(now: number): Overview["pipeline"] {
  return {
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
        paused: false,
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
        paused: false,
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
        paused: false,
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
        paused: false,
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
        paused: false,
      },
    ],
    finishing: [],
  };
}

function recent(now: number): Overview["recent"] {
  return [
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
  ];
}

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
    servers: liveServers(now),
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
    pipeline: pipeline(now),
    done_today: { completed: 36, failed: 2, repaired: 11 },
    recent: recent(now),
  };
}
