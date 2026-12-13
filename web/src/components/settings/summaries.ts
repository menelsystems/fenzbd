import { humanize } from "./settings-model";
import type { Collection, Tree } from "./settings-model";

const DAY_NAMES = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] as const;

function str(value: unknown): string {
  return typeof value === "string" || typeof value === "number" ? String(value) : "";
}

function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

function parts(...items: (string | false | undefined)[]): string {
  return items.filter((item): item is string => typeof item === "string" && item !== "").join(" · ");
}

const SUMMARIES: Readonly<Record<Collection, (item: Tree) => string>> = {
  servers: (item) =>
    parts(
      `${str(item["host"])}:${str(item["port"])}`,
      `${str(item["connections"])} conns`,
      item["tls"] === true && "TLS",
      `priority ${str(item["priority"])}`,
      item["enabled"] === false && "off",
    ),
  categories: (item) =>
    parts(
      str(item["dir"]) || "—",
      item["priority"] !== "default" && humanize(str(item["priority"])),
      item["post_processing"] !== "default" && humanize(str(item["post_processing"])),
      str(item["script"]),
    ),
  feeds: (item) => parts(str(list(item["urls"])[0]), str(item["category"]), item["enabled"] === false && "off"),
  schedules: (item) => {
    const days = list(item["days"]).map(Number);
    return parts(
      str(item["time"]),
      days.length === 0 ? "daily" : days.map((day) => DAY_NAMES[day - 1] ?? "").join(" "),
      str(item["action"]),
      str(item["argument"]),
      item["enabled"] === false && "off",
    );
  },
  sorters: (item) => parts(str(item["pattern"]), item["enabled"] === false && "off"),
  indexers: (item) => parts(str(item["host"]), item["enabled"] === false && "off"),
};

export function summaryOf(collection: Collection): (item: Tree) => string {
  return SUMMARIES[collection];
}

export function itemLabel(collection: Collection, name: string, item: Tree): string {
  if (collection === "servers") {
    return str(item["display_name"]) || name;
  }
  return collection === "categories" && name === "default" ? "Default" : name;
}
