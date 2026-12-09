/*
 * Builds an `Overview` from the plain SABnzbd `/api` when `/fenzbd/v1` is not available. The
 * result has no per-server speed history or article data: speed samples are collected here,
 * client-side, as one combined series.
 */
import { sab } from "./client";
import type {
  FullStatus,
  History,
  HistoryItem,
  HistorySlot,
  JobCard,
  JobPriority,
  Overview,
  Queue,
  QueueSlot,
  ServerLive,
} from "./types";
import { parseTimeLeft } from "~/lib/format";

const KIB = 1024;
const MIB = KIB * KIB;
const GIB = MIB * KIB;
const SAMPLE_MS = 5000;
const MAX_SAMPLES = 120;
const QUEUED_SHOWN = 3;
const RECENT_SHOWN = 5;

const UNIT_POWER: Record<string, number> = { "": 0, K: 1, M: 2, G: 3, T: 4, P: 5 };

/** Parses `to_units` output such as `1.5 M` or `312 G` into bytes. */
export function parseUnits(text: string): number {
  const match = /^\s*(?<num>[\d.]+)\s*(?<unit>[KMGTP]?)/u.exec(text);
  const num = Number(match?.groups?.["num"] ?? 0);
  const power = UNIT_POWER[match?.groups?.["unit"] ?? ""] ?? 0;
  return num * KIB ** power;
}

const PRIORITIES = new Set<string>(["Force", "Repair", "High", "Normal", "Low", "Paused"]);

function priorityName(value: string | number): JobPriority {
  const name = String(value);
  return PRIORITIES.has(name) ? (name as JobPriority) : "Normal";
}

function slotCard(slot: QueueSlot): JobCard {
  const total = Number(slot.mb) * MIB;
  const left = Number(slot.mbleft) * MIB;
  return {
    nzo_id: slot.nzo_id,
    name: slot.filename,
    category: slot.cat,
    size_bytes: total,
    priority: slot.status === "Paused" ? "Paused" : priorityName(slot.priority),
    progress: total > 0 ? (total - left) / total : null,
    eta_secs: parseTimeLeft(slot.timeleft) || null,
    detail: null,
    waiting_until: null,
    paused: slot.status === "Paused",
  };
}

function historyCard(slot: HistorySlot): JobCard {
  return {
    nzo_id: slot.nzo_id,
    name: slot.name,
    category: slot.category,
    size_bytes: slot.bytes,
    priority: "Normal",
    progress: null,
    eta_secs: null,
    detail: slot.action_line || slot.status,
    waiting_until: null,
    paused: false,
  };
}

function repairedBlocks(slot: HistorySlot): number | null {
  const repair = slot.stage_log.find((stage) => stage.name === "Repair");
  const line = repair?.actions.find((action) => /repaired/iu.test(action));
  if (line === undefined) {
    return null;
  }
  const match = /(?<blocks>\d+)\s+blocks?/iu.exec(line);
  return match?.groups?.["blocks"] === undefined ? 0 : Number(match.groups["blocks"]);
}

function historyItem(slot: HistorySlot): HistoryItem {
  return {
    nzo_id: slot.nzo_id,
    name: slot.name,
    category: slot.category,
    size_bytes: slot.bytes,
    status: slot.status === "Failed" ? "Failed" : "Completed",
    fail_message: slot.fail_message,
    repaired_blocks: repairedBlocks(slot),
    storage: slot.storage,
    completed_at: slot.completed * 1000,
  };
}

function serverLive(server: FullStatus["servers"][number]): ServerLive {
  const busy = server.serveractiveconn;
  let state: ServerLive["state"] = busy > 0 ? "active" : "idle";
  if (!server.serveractive) {
    state = "disabled";
  } else if (server.servererror) {
    state = "penalised";
  }
  return {
    id: server.servername,
    display_name: server.servername,
    priority: server.serverpriority,
    optional: server.serveroptional,
    required: false,
    enabled: server.serveractive,
    state,
    reason: server.servererror || null,
    retry_at: null,
    connections_busy: busy,
    connections_total: server.servertotalconn,
    bps: parseUnits(server.serverbps),
    bytes_today: 0,
    articles_today: 0,
    missing_today: 0,
  };
}

const samples: { t: number; bps: number[] }[] = [];

function recordSample(now: number, bps: number): void {
  const last = samples.at(-1);
  if (last && now - last.t < SAMPLE_MS) {
    return;
  }
  samples.push({ t: now, bps: [bps] });
  if (samples.length > MAX_SAMPLES) {
    samples.shift();
  }
}

const POST_REPAIR = new Set(["QuickCheck", "Verifying", "Repairing"]);
const POST_UNPACK = new Set(["Extracting"]);
const POST_FINISH = new Set(["Moving", "Running"]);

function startOfToday(now: number): number {
  const date = new Date(now);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

export function buildOverview(queue: Queue, history: History, status: FullStatus | null, now: number): Overview {
  const speed = Number(queue.kbpersec) * KIB;
  recordSample(now, speed);
  const downloading = queue.slots.filter((slot) => slot.status === "Downloading");
  const waiting = queue.slots.filter((slot) => slot.status !== "Downloading");
  const post = history.slots.filter((slot) => slot.loaded || (slot.status !== "Completed" && slot.status !== "Failed"));
  const finished = history.slots.filter((slot) => slot.status === "Completed" || slot.status === "Failed");
  const midnight = startOfToday(now);
  const today = finished.filter((slot) => slot.completed * 1000 >= midnight);
  const [first] = downloading;
  const limit = Number(queue.speedlimit_abs);
  return {
    speed_bps: speed,
    remaining_bytes: Number(queue.mbleft) * MIB,
    timeleft_secs: queue.paused || speed <= 0 ? null : parseTimeLeft(queue.timeleft),
    today_bytes: parseUnits(history.day_size),
    free_bytes: { incomplete: Number(queue.diskspace1) * GIB, complete: Number(queue.diskspace2) * GIB },
    paused: queue.paused,
    paused_until: null,
    speed_limit_bps: limit > 0 ? limit : null,
    speed_history: {
      interval_ms: SAMPLE_MS,
      servers: [{ id: "all", display_name: "All servers" }],
      samples: [...samples],
    },
    servers: (status?.servers ?? []).map((server) => serverLive(server)),
    current_job: first
      ? {
          nzo_id: first.nzo_id,
          name: first.filename,
          category: first.cat,
          size_bytes: Number(first.mb) * MIB,
          file_count: 0,
          article_count: 0,
          articles_done: 0,
          added_at: first.time_added * 1000,
        }
      : null,
    pipeline: {
      queued: waiting.slice(0, QUEUED_SHOWN).map((slot) => slotCard(slot)),
      queued_total: waiting.length,
      downloading: downloading.map((slot) => slotCard(slot)),
      repair: post.filter((slot) => POST_REPAIR.has(slot.status)).map((slot) => historyCard(slot)),
      unpack: post.filter((slot) => POST_UNPACK.has(slot.status)).map((slot) => historyCard(slot)),
      finishing: post.filter((slot) => POST_FINISH.has(slot.status)).map((slot) => historyCard(slot)),
    },
    done_today: {
      completed: today.filter((slot) => slot.status === "Completed").length,
      failed: today.filter((slot) => slot.status === "Failed").length,
      repaired: today.filter((slot) => repairedBlocks(slot) !== null).length,
    },
    recent: finished.slice(0, RECENT_SHOWN).map((slot) => historyItem(slot)),
  };
}

export async function overviewFromSab(signal?: AbortSignal): Promise<Overview> {
  const options = signal ? { signal } : {};
  const [queue, history, status] = await Promise.all([
    sab<{ queue: Queue }>("queue", { limit: 50 }, options),
    sab<{ history: History }>("history", { limit: 50 }, options),
    sab<{ status: FullStatus }>("fullstatus", { skip_dashboard: 1 }, options).catch(() => null),
  ]);
  return buildOverview(queue.queue, history.history, status?.status ?? null, Date.now());
}
