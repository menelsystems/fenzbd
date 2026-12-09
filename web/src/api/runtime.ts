/*
 * Values the Rust server substitutes into the SPA shell (`{{APIKEY}}`, `{{CSRF}}`, ...).
 * An unsubstituted placeholder (dev server, tests) reads as empty.
 */

export type Runtime = {
  apikey: string;
  csrf: string;
  base: string;
  login: boolean;
  message: string;
};

function readMeta(name: string): string {
  if (typeof document === "undefined") {
    return "";
  }
  const value = document.querySelector<HTMLMetaElement>(`meta[name="${name}"]`)?.content ?? "";
  return value.startsWith("{{") ? "" : value.trim();
}

function devApiKey(): string {
  const value: unknown = import.meta.env["VITE_FENZBD_APIKEY"];
  return typeof value === "string" ? value : "";
}

export function readRuntime(): Runtime {
  return {
    apikey: readMeta("fenzbd-apikey") || devApiKey(),
    csrf: readMeta("fenzbd-csrf"),
    base: readMeta("fenzbd-base").replace(/\/+$/u, ""),
    login: readMeta("fenzbd-login") === "1",
    message: readMeta("fenzbd-message"),
  };
}

let cached: Runtime | null = null;

export function runtime(): Runtime {
  cached ??= readRuntime();
  return cached;
}

/** Replaces the api key after `set_apikey`. */
export function setApiKey(apikey: string): void {
  cached = { ...runtime(), apikey };
}

/** Test hook. */
export function resetRuntime(next: Partial<Runtime> = {}): void {
  cached = { ...readRuntime(), ...next };
}
