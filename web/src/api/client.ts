import createClient from "openapi-fetch";
import type { paths } from "./generated/schema";
import { runtime } from "./runtime";

/**
 * A transport, auth or `{status:false,error}` failure. `notAvailable` marks a 404 from the
 * native API (an unknown job, for instance).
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
export function authHeaders(): Record<string, string> {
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

/** The native API (`/api/v1`), typed by the generated OpenAPI schema. */
export function api() {
  const { base } = runtime();
  return createClient<paths>({
    // Absolute: openapi-fetch builds a `Request`, which needs one outside a browser page.
    baseUrl: `${globalThis.location.origin}${base}`,
    headers: { Accept: "application/json", ...authHeaders() },
    cache: "no-store",
    redirect: "error",
  });
}

type Outcome<Data> = { data?: Data; error?: unknown; response: Response };

function errorMessage(body: unknown, response: Response): string {
  if (isRecord(body) && isRecord(body["error"]) && typeof body["error"]["message"] === "string") {
    return body["error"]["message"];
  }
  return `HTTP ${response.status}`;
}

/** Success of a native API call without a body (204), or an {@link ApiError}. */
export function unwrapEmpty({ error, response }: Outcome<unknown>): null {
  if (!response.ok || error !== undefined) {
    throw new ApiError(errorMessage(error, response), response.status, response.status === NOT_FOUND);
  }
  return null;
}

/** The data of a native API call, or an {@link ApiError}. A 404 is marked `notAvailable`. */
export function unwrap<Data>({ data, error, response }: Outcome<Data>): Data {
  if (error !== undefined || data === undefined) {
    throw new ApiError(errorMessage(error, response), response.status, response.status === NOT_FOUND);
  }
  return data;
}
