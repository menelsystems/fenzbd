import type { FieldSpec } from "./config-fields";
import type { ConfigItem } from "~/api/types";
import { categoryLabel } from "~/lib/format";
import { PP_OPTIONS, PRIORITY_OPTIONS } from "~/lib/options";

const SSL_VERIFY = [
  { value: "0", label: "None" },
  { value: "1", label: "Minimal" },
  { value: "2", label: "Medium" },
  { value: "3", label: "Strict" },
] as const;

export const SERVER_SPECS: readonly FieldSpec[] = [
  { key: "name", label: "Name", type: "text" },
  { key: "displayname", label: "Display name", type: "text" },
  { key: "host", label: "Host", type: "text" },
  { key: "port", label: "Port", type: "number" },
  { key: "username", label: "Username", type: "text" },
  { key: "password", label: "Password", type: "password" },
  { key: "connections", label: "Connections", type: "number" },
  { key: "priority", label: "Priority", type: "number" },
  { key: "timeout", label: "Timeout (s)", type: "number" },
  { key: "retention", label: "Retention (days)", type: "number" },
  { key: "ssl_verify", label: "Certificate check", type: "select", options: SSL_VERIFY },
  { key: "notes", label: "Notes", type: "text" },
  { key: "ssl", label: "SSL", type: "bool" },
  { key: "enable", label: "Enabled", type: "bool" },
  { key: "optional", label: "Optional", type: "bool" },
  { key: "required", label: "Required", type: "bool" },
];

export const SERVER_DEFAULTS: ConfigItem = {
  port: 563,
  connections: 8,
  priority: 0,
  timeout: 60,
  retention: 0,
  ssl: 1,
  ssl_verify: 2,
  enable: 1,
  optional: 0,
  required: 0,
};

export function serverSummary(item: ConfigItem): string {
  const parts = [
    `${String(item["host"] ?? "")}:${String(item["port"] ?? "")}`,
    `${String(item["connections"] ?? 0)} conns`,
  ];
  if (item["ssl"] === 1 || item["ssl"] === true) {
    parts.push("SSL");
  }
  parts.push(`priority ${String(item["priority"] ?? 0)}`);
  if (item["enable"] === 0 || item["enable"] === false) {
    parts.push("off");
  }
  return parts.join(" · ");
}

export function serverLabel(item: ConfigItem): string {
  return String(item["displayname"] || item["name"] || "");
}

const SCRIPT_HINT = "Default";

export const CATEGORY_SPECS: readonly FieldSpec[] = [
  { key: "name", label: "Name", type: "text" },
  { key: "dir", label: "Folder", type: "text" },
  { key: "pp", label: "Post-processing", type: "select", options: PP_OPTIONS },
  { key: "priority", label: "Priority", type: "select", options: PRIORITY_OPTIONS },
  { key: "script", label: "Script", type: "text" },
  { key: "newzbin", label: "Indexer groups", type: "list" },
];

export const CATEGORY_DEFAULTS: ConfigItem = { pp: "", priority: -100, script: SCRIPT_HINT, dir: "" };

export function categorySummary(item: ConfigItem): string {
  const pp = PP_OPTIONS.find((option) => option.value === String(item["pp"] ?? ""))?.label ?? "";
  return [String(item["dir"] || "—"), pp, String(item["script"] ?? "")].filter(Boolean).join(" · ");
}

export function categoryItemLabel(item: ConfigItem): string {
  return categoryLabel(String(item["name"] ?? ""));
}

export const RSS_SPECS: readonly FieldSpec[] = [
  { key: "name", label: "Name", type: "text" },
  { key: "uri", label: "Feed URL", type: "text" },
  { key: "cat", label: "Category", type: "text" },
  { key: "pp", label: "Post-processing", type: "select", options: PP_OPTIONS },
  { key: "priority", label: "Priority", type: "select", options: PRIORITY_OPTIONS },
  { key: "script", label: "Script", type: "text" },
  { key: "enable", label: "Enabled", type: "bool" },
  { key: "fetch_duplicates", label: "Fetch duplicates", type: "bool" },
];

export const RSS_DEFAULTS: ConfigItem = { enable: 1, priority: -100, pp: "", script: SCRIPT_HINT };

export function rssSummary(item: ConfigItem): string {
  return [String(item["uri"] ?? ""), item["enable"] === 0 ? "off" : ""].filter(Boolean).join(" · ");
}

export const GENERAL_SPECS: readonly FieldSpec[] = [
  { key: "download_dir", label: "Incomplete folder", type: "text" },
  { key: "complete_dir", label: "Complete folder", type: "text" },
  { key: "dirscan_dir", label: "Watched folder", type: "text" },
  { key: "script_dir", label: "Scripts folder", type: "text" },
  { key: "bandwidth_max", label: "Line speed", type: "text" },
  { key: "cache_limit", label: "Article cache", type: "text" },
  { key: "history_retention", label: "History retention", type: "text" },
  { key: "host", label: "Listen address", type: "text" },
  { key: "port", label: "Port", type: "number" },
  { key: "url_base", label: "URL base", type: "text" },
  { key: "username", label: "Username", type: "text" },
  { key: "password", label: "Password", type: "password" },
  { key: "enable_unrar", label: "Unpack RAR", type: "bool" },
  { key: "enable_7zip", label: "Unpack 7z", type: "bool" },
  { key: "direct_unpack", label: "Direct unpack", type: "bool" },
  { key: "pause_on_post_processing", label: "Pause during post-processing", type: "bool" },
];

export const EMAIL_SPECS: readonly FieldSpec[] = [
  { key: "email_server", label: "SMTP server", type: "text" },
  { key: "email_account", label: "Account", type: "text" },
  { key: "email_pwd", label: "Password", type: "password" },
  { key: "email_from", label: "From", type: "text" },
  { key: "email_to", label: "To", type: "list" },
  {
    key: "email_endjob",
    label: "On job end",
    type: "select",
    options: [
      { value: "0", label: "Never" },
      { value: "1", label: "Always" },
      { value: "2", label: "On failure" },
    ],
  },
  { key: "email_full", label: "Disk full", type: "bool" },
  { key: "email_rss", label: "RSS", type: "bool" },
];

export const NOTIFIER_SECTIONS = [
  { section: "ncenter", title: "macOS Notification Center" },
  { section: "acenter", title: "Windows Action Center" },
  { section: "ntfosd", title: "NotifyOSD" },
  { section: "prowl", title: "Prowl" },
  { section: "pushover", title: "Pushover" },
  { section: "pushbullet", title: "Pushbullet" },
  { section: "apprise", title: "Apprise" },
  { section: "nscript", title: "Notification script" },
] as const;
