import { HttpResponse, http } from "msw";
import { CONFIG, articleMap, history, historySlots, jobFiles, overview, queue, queueSlots } from "./fixtures";
import type { HistorySlot, QueueSlot } from "~/api/types";

type MockState = { paused: boolean; slots: QueueSlot[]; history: HistorySlot[]; calls: string[] };

export const state: MockState = { paused: false, slots: [], history: [], calls: [] };

export function resetMockState(): void {
  state.paused = false;
  state.slots = queueSlots();
  state.history = historySlots(Date.now());
  state.calls = [];
}

resetMockState();

async function readParams(request: Request): Promise<URLSearchParams> {
  const params = new URL(request.url).searchParams;
  if (request.method !== "POST") {
    return params;
  }
  // Uploads only need their text fields here; a body the runtime cannot parse is skipped.
  const form = await request.formData().catch(() => new FormData());
  for (const [key, value] of form) {
    if (typeof value === "string") {
      params.set(key, value);
    }
  }
  return params;
}

const ok = () => HttpResponse.json({ status: true });

function ids(params: URLSearchParams): string[] {
  return (params.get("value") ?? "").split(",").filter(Boolean);
}

function queueAction(params: URLSearchParams): Response {
  const name = params.get("name") ?? "";
  const targets = ids(params);
  if (name === "delete") {
    state.slots = state.slots.filter((item) => !targets.includes(item.nzo_id));
    return HttpResponse.json({ status: true, nzo_ids: targets });
  }
  if (name === "pause" || name === "resume") {
    state.slots = state.slots.map((item) =>
      targets.includes(item.nzo_id) ? { ...item, status: name === "pause" ? "Paused" : "Queued" } : item,
    );
    return HttpResponse.json({ status: true, nzo_ids: targets });
  }
  if (name === "priority") {
    return HttpResponse.json({ position: 0 });
  }
  if (name === "rename") {
    state.slots = state.slots.map((item) =>
      targets.includes(item.nzo_id) ? { ...item, filename: params.get("value2") ?? item.filename } : item,
    );
    return ok();
  }
  const search = (params.get("search") ?? "").toLowerCase();
  const slots = state.slots.filter((item) => item.filename.toLowerCase().includes(search));
  return HttpResponse.json({ queue: queue(slots, state.paused) });
}

function switchJobs(params: URLSearchParams): Response {
  const id = params.get("value") ?? "";
  const to = Number(params.get("value2"));
  const from = state.slots.findIndex((item) => item.nzo_id === id);
  const moving = state.slots[from];
  if (moving && Number.isInteger(to)) {
    state.slots = state.slots.toSpliced(from, 1).toSpliced(to, 0, moving);
  }
  return HttpResponse.json({ result: { position: to, priority: 0 } });
}

function historyAction(params: URLSearchParams): Response {
  if (params.get("name") === "delete") {
    const targets = ids(params);
    state.history = state.history.filter((item) => !targets.includes(item.nzo_id));
    return ok();
  }
  const search = (params.get("search") ?? "").toLowerCase();
  const status = params.get("status") ?? "";
  const matching = state.history.filter(
    (item) => item.name.toLowerCase().includes(search) && (status === "" || item.status === status),
  );
  const start = Number(params.get("start") ?? 0);
  const requested = Number(params.get("limit") ?? 0);
  const limit = requested > 0 ? requested : matching.length;
  return HttpResponse.json({
    history: { ...history(matching.slice(start, start + limit)), noofslots: matching.length },
  });
}

function getConfig(params: URLSearchParams): Response {
  const section = params.get("section");
  if (section === null) {
    return HttpResponse.json({ config: CONFIG });
  }
  const value = CONFIG[section];
  return HttpResponse.json({ config: value === undefined ? {} : { [section]: value } });
}

const ROUTES: Record<string, (params: URLSearchParams) => Response> = {
  queue: queueAction,
  switch: switchJobs,
  history: historyAction,
  get_config: getConfig,
  get_cats: () => HttpResponse.json({ categories: ["*", "movies", "tv", "audio", "docs"] }),
  get_scripts: () => HttpResponse.json({ scripts: ["None", "notify-plex.sh"] }),
  get_files: () => HttpResponse.json({ files: jobFiles() }),
  version: () => HttpResponse.json({ version: "4.5.0" }),
  pause: () => {
    state.paused = true;
    return ok();
  },
  resume: () => {
    state.paused = false;
    return ok();
  },
  addurl: () => HttpResponse.json({ status: true, nzo_ids: ["SABnzbd_nzo_added"] }),
  addfile: () => HttpResponse.json({ status: true, nzo_ids: ["SABnzbd_nzo_added"] }),
  config: (params) =>
    params.get("name") === "test_server"
      ? HttpResponse.json({ value: { result: true, message: "Connection Successful!" } })
      : ok(),
};

async function respond(request: Request): Promise<Response> {
  const params = await readParams(request);
  const mode = params.get("mode") ?? "";
  state.calls.push([mode, params.get("name"), params.get("value"), params.get("value2")].filter(Boolean).join(" "));
  const route = ROUTES[mode];
  return route ? route(params) : ok();
}

export const handlers = [
  http.get("*/api", ({ request }) => respond(request)),
  http.post("*/api", ({ request }) => respond(request)),
  http.get("*/fenzbd/v1/version", () => HttpResponse.json({ version: "0.1.0", api_version: 1 })),
  http.get("*/fenzbd/v1/overview", () => HttpResponse.json(overview(Date.now(), state.paused))),
  http.get("*/fenzbd/v1/jobs/:id/articles", ({ params }) => HttpResponse.json(articleMap(String(params["id"])))),
];
