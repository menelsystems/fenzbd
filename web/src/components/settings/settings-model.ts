import type { SettingsField, SettingsGroup } from "~/api/types";

/** Settings managed elsewhere (the API key panel), not in the forms. */
export const NOT_IN_FORMS: ReadonlySet<string> = new Set(["web.api_key", "web.nzb_key"]);

/** The placeholder for an item's name in field paths of named collections. */
export const NAME = "{name}";

/** What a secret that is set reads as; sending it back leaves it unchanged. */
export const MASK = "********";

export type Collection = "servers" | "categories" | "feeds" | "schedules" | "sorters" | "indexers";

export type SettingsPage = {
  id: string;
  label: string;
  /** Group paths shown as forms, in order. */
  groups: readonly string[];
  /** A named collection listed below the forms. */
  collection?: Collection;
};

export const PAGES: readonly SettingsPage[] = [
  { id: "general", label: "General", groups: ["web", "web.tls", "logging"] },
  { id: "folders", label: "Folders", groups: ["paths"] },
  { id: "downloads", label: "Downloads", groups: ["downloads", "downloads.duplicates", "downloads.unwanted", "quota"] },
  { id: "post-processing", label: "Post-processing", groups: ["post_processing", "history"] },
  { id: "servers", label: "Servers", groups: [], collection: "servers" },
  { id: "categories", label: "Categories", groups: [], collection: "categories" },
  { id: "rss", label: "RSS", groups: ["rss"], collection: "feeds" },
  { id: "schedules", label: "Schedules", groups: [], collection: "schedules" },
  { id: "sorting", label: "Sorting", groups: [], collection: "sorters" },
  { id: "indexers", label: "Indexers", groups: [], collection: "indexers" },
  {
    id: "notifications",
    label: "Notifications",
    groups: [
      "email",
      "notifications.webhook",
      "notifications.pushover",
      "notifications.pushbullet",
      "notifications.prowl",
      "notifications.script",
    ],
  },
];

export function findPage(id: string): SettingsPage | undefined {
  return PAGES.find((page) => page.id === id);
}

export type Tree = Record<string, unknown>;

function isTree(value: unknown): value is Tree {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** The value at a dotted `path`. */
export function getAt(tree: unknown, path: string): unknown {
  let node: unknown = tree;
  for (const key of path.split(".")) {
    if (!isTree(node)) {
      return undefined;
    }
    node = node[key];
  }
  return node;
}

/** A merge patch setting each dotted path of `edits` to its value. */
export function buildPatch(edits: Readonly<Record<string, unknown>>): Tree {
  const patch: Tree = {};
  for (const [path, value] of Object.entries(edits)) {
    const keys = path.split(".");
    let node = patch;
    for (const key of keys.slice(0, -1)) {
      const next = node[key];
      if (isTree(next)) {
        node = next;
      } else {
        const created: Tree = {};
        node[key] = created;
        node = created;
      }
    }
    const last = keys.at(-1);
    if (last !== undefined) {
      node[last] = value;
    }
  }
  return patch;
}

/** `field` for item `name` of its collection. */
export function forItem(field: SettingsField, name: string): SettingsField {
  return { ...field, path: field.path.replace(NAME, name), env: field.env.replace("{NAME}", name.toUpperCase()) };
}

export function groupAt(groups: readonly SettingsGroup[], path: string): SettingsGroup | undefined {
  return groups.find((group) => group.path === path);
}

/** `web_no_login` → `Web no login`. */
export function humanize(value: string): string {
  const text = value.replaceAll("_", " ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

const UNIT_SUFFIX: Readonly<Record<string, string>> = {
  bps: "/s",
  secs: "s",
  mins: "min",
  days: "days",
  percent: "%",
};

/** The label with its unit, e.g. `Timeout (s)`. Byte sizes take units in the value instead. */
export function labelWithUnit(field: SettingsField): string {
  const suffix = field.unit === null ? undefined : UNIT_SUFFIX[field.unit];
  if (suffix === undefined || field.unit === "bps") {
    return field.label;
  }
  return `${field.label} (${suffix})`;
}

const SIZE_UNITS = ["", "K", "M", "G", "T"] as const;
const KIB = 1024;

/** A byte count as fenzbd reads sizes: `0`, `512`, `100M`, `1.5G`. */
export function formatSize(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= KIB && unit < SIZE_UNITS.length - 1 && value % KIB === 0) {
    value /= KIB;
    unit += 1;
  }
  if (value >= KIB && unit < SIZE_UNITS.length - 1) {
    value /= KIB;
    unit += 1;
  }
  const shown = Number.isInteger(value) ? String(value) : value.toFixed(1);
  return `${shown}${SIZE_UNITS[unit] ?? ""}`;
}

/** Whether `field` holds a byte size (typed with units). */
export function isSize(field: SettingsField): boolean {
  return field.unit === "bytes" || field.unit === "bps";
}

export function splitList(text: string): string[] {
  return text
    .split(",")
    .map((item) => item.trim())
    .filter((item) => item !== "");
}

/** Whether `locked` (path → variable) sets `path` or something under it. */
export function lockedBy(locked: Readonly<Record<string, string>>, path: string): string | undefined {
  for (const [lockedPath, variable] of Object.entries(locked)) {
    if (lockedPath === path || lockedPath.startsWith(`${path}.`) || path.startsWith(`${lockedPath}.`)) {
      return variable;
    }
  }
  return undefined;
}

/** An edit as the API takes it: lists split, numbers parsed (sizes stay text, with units). */
export function toPatchValue(field: SettingsField, edit: unknown): unknown {
  if (typeof edit !== "string") {
    return edit;
  }
  if (field.kind === "list") {
    return splitList(edit);
  }
  if (field.kind === "integer" || field.kind === "number") {
    const trimmed = edit.trim();
    // Empty resets to the default; sizes keep their units for the server to read.
    if (trimmed === "") {
      return null;
    }
    return isSize(field) ? trimmed : Number(trimmed);
  }
  return edit;
}

/**
 * Fields in display order: the on/off switch first, then inputs, then the other toggles, so
 * rows of a two-column grid line up.
 */
function isSwitch(field: SettingsField): boolean {
  return field.kind === "bool" && field.path.split(".").at(-1) === "enabled";
}

export function displayParts(fields: readonly SettingsField[]): SettingsField[][] {
  return [
    fields.filter((field) => isSwitch(field)),
    fields.filter((field) => field.kind !== "bool"),
    fields.filter((field) => field.kind === "bool" && !isSwitch(field)),
  ].filter((part) => part.length > 0);
}
