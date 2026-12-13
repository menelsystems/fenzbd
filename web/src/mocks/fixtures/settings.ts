import fields from "./settings-fields.json";
import values from "./settings-values.json";
import type { Settings, SettingsGroup, SettingsView } from "~/api/types";

/** Field metadata as the server serves it (generated from the schema). */
export const SETTINGS_FIELDS = fields as SettingsGroup[];

export function settingsValues(): Settings {
  return structuredClone(values) as Settings;
}

export function settingsView(settings: Settings): SettingsView {
  return { values: settings, locked: { "web.port": "FENZBD_WEB__PORT" }, file: "/config/fenzbd.toml" };
}

/** RFC 7386 merge patch, as the server applies it. */
export function mergePatch(target: unknown, patch: unknown): unknown {
  if (typeof patch !== "object" || patch === null || Array.isArray(patch)) {
    return patch;
  }
  const base: Record<string, unknown> =
    typeof target === "object" && target !== null && !Array.isArray(target)
      ? { ...(target as Record<string, unknown>) }
      : {};
  const entries = Object.entries(patch);
  const removed = new Set(entries.filter(([, value]) => value === null).map(([key]) => key));
  const kept = Object.entries(base).filter(([key]) => !removed.has(key));
  const merged = entries
    .filter(([, value]) => value !== null)
    .map(([key, value]) => [key, mergePatch(base[key], value)] as const);
  return Object.fromEntries([...kept, ...merged]);
}
