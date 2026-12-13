import { HttpResponse, http } from "msw";
import { CONFIG, articleMap, historyEntries, jobFiles, overview, queueJobs, queuePage, speedHistory } from "./fixtures";
import { SETTINGS_FIELDS, mergePatch, settingsValues, settingsView } from "./fixtures/settings";
import type { HistoryEntry, QueueJob, Settings } from "~/api/types";

type MockState = {
  paused: boolean;
  jobs: QueueJob[];
  history: HistoryEntry[];
  calls: string[];
  settings: Settings;
};

export const state: MockState = { paused: false, jobs: [], history: [], calls: [], settings: settingsValues() };

export function resetMockState(): void {
  state.paused = false;
  state.jobs = queueJobs();
  state.history = historyEntries(Date.now());
  state.calls = [];
  state.settings = settingsValues();
}

resetMockState();

async function readParams(request: Request): Promise<URLSearchParams> {
  const params = new URL(request.url).searchParams;
  if (request.method !== "POST") {
    return params;
  }
  const form = await request.formData().catch(() => new FormData());
  for (const [key, value] of form) {
    if (typeof value === "string") {
      params.set(key, value);
    }
  }
  return params;
}

const ok = () => HttpResponse.json({ status: true });
const noContent = () => new HttpResponse(null, { status: 204 });

function page<Item>(items: Item[], url: URL): { items: Item[]; total: number; queue_size: number } {
  const offset = Number(url.searchParams.get("offset") ?? 0);
  const limit = Number(url.searchParams.get("limit") ?? 0);
  return {
    items: items.slice(offset, limit > 0 ? offset + limit : undefined),
    total: items.length,
    queue_size: state.jobs.length,
  };
}

function listQueue(request: Request): Response {
  const url = new URL(request.url);
  const search = (url.searchParams.get("search") ?? "").toLowerCase();
  const all = queuePage(state.jobs).items.filter((job) => job.name.toLowerCase().includes(search));
  return HttpResponse.json(page(all, url));
}

type Bulk = { ids: string[]; action: string; priority?: QueueJob["priority"]; category?: string };

function bulk(body: Bulk): Response {
  state.calls.push(`bulk ${body.action} ${body.ids.join(",")}`);
  const targets = new Set(body.ids);
  state.jobs =
    body.action === "delete"
      ? state.jobs.filter((job) => !targets.has(job.id))
      : state.jobs.map((job) => {
          if (!targets.has(job.id)) {
            return job;
          }
          if (body.action === "pause" || body.action === "resume") {
            return { ...job, state: body.action === "pause" ? "paused" : "queued" };
          }
          if (body.action === "priority" && body.priority) {
            return { ...job, priority: body.priority };
          }
          return body.action === "category" ? { ...job, category: body.category ?? null } : job;
        });
  return noContent();
}

function moveJob(id: string, to: number): Response {
  state.calls.push(`move ${id} ${to}`);
  const from = state.jobs.findIndex((job) => job.id === id);
  const moving = state.jobs[from];
  if (moving) {
    state.jobs = state.jobs.toSpliced(from, 1).toSpliced(to, 0, moving);
  }
  return noContent();
}

function listHistory(request: Request): Response {
  const url = new URL(request.url);
  const search = (url.searchParams.get("search") ?? "").toLowerCase();
  const status = url.searchParams.get("status") ?? "";
  const matching = state.history.filter(
    (item) => item.name.toLowerCase().includes(search) && (status === "" || item.state === status),
  );
  return HttpResponse.json(page(matching, url));
}

function getConfig(params: URLSearchParams): Response {
  const section = params.get("section");
  if (section === null) {
    return HttpResponse.json({ config: CONFIG });
  }
  const value = CONFIG[section];
  return HttpResponse.json({ config: value === undefined ? {} : { [section]: value } });
}

/** The SABnzbd shim, for the config screens that still use it. */
const ROUTES: Record<string, (params: URLSearchParams) => Response> = {
  get_config: getConfig,
  get_cats: () => HttpResponse.json({ categories: ["*", "movies", "tv", "audio", "docs"] }),
  get_scripts: () => HttpResponse.json({ scripts: ["None", "notify-plex.sh"] }),
  version: () => HttpResponse.json({ version: "4.5.0" }),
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
  http.get("*/api/v1/version", () => HttpResponse.json({ version: "0.1.0", api_version: 1 })),
  http.get("*/api/v1/overview", () => HttpResponse.json(overview(Date.now(), state.paused))),
  http.get("*/api/v1/speed", () => HttpResponse.json(speedHistory(Date.now()))),
  http.get("*/api/v1/settings", () => HttpResponse.json(settingsView(state.settings))),
  http.get("*/api/v1/settings/fields", () => HttpResponse.json(SETTINGS_FIELDS)),
  http.patch("*/api/v1/settings", async ({ request }) => {
    const patch: unknown = await request.json();
    state.calls.push(`settings ${JSON.stringify(patch)}`);
    state.settings = mergePatch(state.settings, patch) as Settings;
    return HttpResponse.json(settingsView(state.settings));
  }),
  http.post("*/api/v1/status/pause", () => {
    state.paused = true;
    state.calls.push("pause");
    return noContent();
  }),
  http.post("*/api/v1/status/resume", () => {
    state.paused = false;
    state.calls.push("resume");
    return noContent();
  }),
  http.put("*/api/v1/status/speed-limit", async ({ request }) => {
    state.calls.push(`speed-limit ${JSON.stringify(await request.json())}`);
    return noContent();
  }),
  http.get("*/api/v1/queue", ({ request }) => listQueue(request)),
  http.post("*/api/v1/queue", () => {
    state.calls.push("upload");
    return HttpResponse.json({ ids: ["SABnzbd_nzo_added"] }, { status: 201 });
  }),
  http.post("*/api/v1/queue/url", async ({ request }) => {
    const body = (await request.json()) as { url: string };
    state.calls.push(`addurl ${body.url}`);
    return HttpResponse.json({ ids: ["SABnzbd_nzo_added"] }, { status: 201 });
  }),
  http.post("*/api/v1/queue/bulk", async ({ request }) => bulk((await request.json()) as Bulk)),
  http.patch("*/api/v1/queue/:id", async ({ params, request }) => {
    const body = (await request.json()) as { name?: string };
    const id = String(params["id"]);
    state.calls.push(`rename ${id} ${body.name ?? ""}`);
    state.jobs = state.jobs.map((job) => (job.id === id && body.name ? { ...job, name: body.name } : job));
    return noContent();
  }),
  http.post("*/api/v1/queue/:id/move", async ({ params, request }) =>
    moveJob(String(params["id"]), ((await request.json()) as { position: number }).position),
  ),
  http.get("*/api/v1/queue/:id/files", () => HttpResponse.json(jobFiles())),
  http.get("*/api/v1/queue/:id/articles", ({ params }) => HttpResponse.json(articleMap(String(params["id"])))),
  http.get("*/api/v1/history", ({ request }) => listHistory(request)),
  http.delete("*/api/v1/history/:id", ({ params }) => {
    state.history = state.history.filter((item) => item.id !== String(params["id"]));
    return noContent();
  }),
  http.post("*/api/v1/history/retry-failed", () => HttpResponse.json({ ids: [] })),
  http.post("*/api/v1/history/:id/retry", ({ params }) => {
    state.calls.push(`retry ${String(params["id"])}`);
    return HttpResponse.json({ id: "SABnzbd_nzo_retry" }, { status: 201 });
  }),
];
