import { runtime } from "./runtime";

/**
 * A transport, auth or `{status:false,error}` failure. `notAvailable` marks a `/fenzbd/v1`
 * endpoint the server does not have (plain SABnzbd, older fenzbd, unknown job).
 */
export class ApiError extends Error {
  public readonly status: number;
  public readonly notAvailable: boolean;

  public constructor(message: string, status = 0, notAvailable = false) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.notAvailable = notAvailable;
  }
}

const NOT_FOUND = 404;

export function isNotAvailable(error: unknown): boolean {
  return error instanceof ApiError && error.notAvailable;
}

export type ParamValue = string | number | boolean | null | undefined;
export type Params = Record<string, ParamValue>;

/** Calls that carry no secrets and change nothing; they may use GET. */
const READS = new Set([
  "queue",
  "history",
  "get_cats",
  "get_scripts",
  "get_files",
  "get_config",
  "fullstatus",
  "server_stats",
  "warnings",
  "version",
]);

function toSearchParams(params: Params): URLSearchParams {
  const out = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (typeof value === "boolean") {
      out.append(key, value ? "1" : "0");
    } else if (value !== null && value !== undefined) {
      out.append(key, String(value));
    }
  }
  return out;
}

/** The api key travels in `X-Api-Key` (never in a URL); the CSRF token pairs with a session. */
function authHeaders(): Record<string, string> {
  const { apikey, csrf } = runtime();
  const headers: Record<string, string> = {};
  if (apikey) {
    headers["X-Api-Key"] = apikey;
  }
  if (csrf) {
    headers["X-SABnzbd-CSRF"] = csrf;
  }
  return headers;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

async function readFailure(response: Response): Promise<ApiError> {
  const body = await response.text().catch(() => "");
  const text = body.trim();
  return new ApiError(text || `HTTP ${response.status}`, response.status);
}

export type CallOptions = { files?: File[]; signal?: AbortSignal };

function send(mode: string, params: Params, options: CallOptions): Promise<Response> {
  const { base } = runtime();
  const body = toSearchParams({ mode, output: "json", ...params });
  const url = `${base}/api`;
  const init: RequestInit = { cache: "no-store", headers: authHeaders() };
  if (options.signal) {
    init.signal = options.signal;
  }
  if (options.files && options.files.length > 0) {
    const form = new FormData();
    for (const [key, value] of body) {
      form.append(key, value);
    }
    for (const file of options.files) {
      form.append("nzbfile", file, file.name);
    }
    return fetch(url, { ...init, body: form, method: "POST", redirect: "error" });
  }
  if (READS.has(mode) && params["name"] === undefined) {
    return fetch(`${url}?${body.toString()}`, { ...init, redirect: "error" });
  }
  return fetch(url, { ...init, body, method: "POST", redirect: "error" });
}

/**
 * Calls the SABnzbd `/api`. Reads go out as GET, mutations as a urlencoded POST, uploads as
 * multipart (`nzbfile`); credentials are headers in every case. A `{"status": false}` reply,
 * with or without `error`, is a failure.
 */
export async function sab<Result>(mode: string, params: Params = {}, options: CallOptions = {}): Promise<Result> {
  const response = await send(mode, params, options);
  if (!response.ok) {
    throw await readFailure(response);
  }
  const json: unknown = await response.json();
  if (isRecord(json) && json["status"] === false) {
    const action = typeof params["name"] === "string" ? `${mode} ${params["name"]}` : mode;
    throw new ApiError(typeof json["error"] === "string" ? json["error"] : `${action} failed`);
  }
  // The SABnzbd API has no schema; callers name the shape they expect.
  return json as Result;
}

/** GETs a `/fenzbd/v1` JSON endpoint. */
export async function fenzbd<Result>(path: string, signal?: AbortSignal): Promise<Result> {
  const { base } = runtime();
  const headers: Record<string, string> = { Accept: "application/json", ...authHeaders() };
  const init: RequestInit = { cache: "no-store", headers };
  if (signal) {
    init.signal = signal;
  }
  const response = await fetch(`${base}/fenzbd/v1/${path}`, { ...init, redirect: "error" });
  const type = response.headers.get("content-type") ?? "";
  if (response.status === NOT_FOUND || (response.ok && !type.includes("json"))) {
    throw new ApiError(`fenzbd/v1/${path} not available`, response.status, true);
  }
  if (!response.ok) {
    throw await readFailure(response);
  }
  const json: unknown = await response.json();
  // Shapes follow docs/design/dashboard-api.md (generated types).
  return json as Result;
}
