const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"] as const;
const KIB = 1024;
/** Below this, one more decimal keeps three significant digits. */
const TEN = 10;

/** Binary-prefixed size with three significant digits: `2.31 GB`, `612 MB`, `0 B`. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }
  let value = bytes;
  let unit = 0;
  while (value >= KIB && unit < UNITS.length - 1) {
    value /= KIB;
    unit += 1;
  }
  let digits = 2;
  if (value >= 100 || unit === 0) {
    digits = 0;
  } else if (value >= TEN) {
    digits = 1;
  }
  return `${value.toFixed(digits)} ${UNITS[unit] ?? "B"}`;
}

/** Speed in MB/s as a bare number string: `44.6`, `0.0`. */
export function formatMbps(bps: number): string {
  const mbps = Math.max(0, bps) / (KIB * KIB);
  return mbps >= 100 ? mbps.toFixed(0) : mbps.toFixed(1);
}

/** Speed with its unit, picking KB/s below 1 MB/s. */
export function formatSpeed(bps: number): string {
  if (bps <= 0) {
    return "0 B/s";
  }
  if (bps < KIB * KIB) {
    return `${Math.round(bps / KIB)} KB/s`;
  }
  return `${formatMbps(bps)} MB/s`;
}

const MINUTE = 60;
const HOUR = 3600;
const DAY = 86_400;

const pad2 = (value: number) => String(value).padStart(2, "0");

/** Compact duration: `8m 06s`, `1h 12m`, `2d 4h`, `45s`. */
export function formatDuration(totalSeconds: number | null): string {
  if (totalSeconds === null || !Number.isFinite(totalSeconds) || totalSeconds <= 0) {
    return "—";
  }
  const secs = Math.round(totalSeconds);
  if (secs < MINUTE) {
    return `${secs}s`;
  }
  if (secs < HOUR) {
    return `${Math.floor(secs / MINUTE)}m ${pad2(secs % MINUTE)}s`;
  }
  if (secs < DAY) {
    return `${Math.floor(secs / HOUR)}h ${pad2(Math.floor((secs % HOUR) / MINUTE))}m`;
  }
  return `${Math.floor(secs / DAY)}d ${Math.floor((secs % DAY) / HOUR)}h`;
}

/** Relative time for a past instant in ms: `4 min ago`, `3 h ago`, `2 d ago`. */
export function formatAgo(atMs: number, nowMs: number): string {
  const secs = Math.max(0, Math.round((nowMs - atMs) / 1000));
  if (secs < MINUTE) {
    return "just now";
  }
  if (secs < HOUR) {
    return `${Math.floor(secs / MINUTE)} min ago`;
  }
  if (secs < DAY) {
    return `${Math.floor(secs / HOUR)} h ago`;
  }
  return `${Math.floor(secs / DAY)} d ago`;
}

const numberFormat = new Intl.NumberFormat("en-US");

/** Grouped integer: `1,600`. */
export function formatCount(value: number): string {
  return numberFormat.format(value);
}

/** Percent with one decimal below 10%: `0.7%`, `12%`. */
export function formatPercent(fraction: number): string {
  const pct = Math.max(0, fraction) * 100;
  return pct < TEN ? `${pct.toFixed(1)}%` : `${Math.round(pct)}%`;
}

/** Local date and time for a ms timestamp: `2026-12-08 14:03`. */
export function formatDateTime(atMs: number): string {
  const date = new Date(atMs);
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())} ${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
}

/** Display name for a SABnzbd category value (`*` and `None` are the default). */
export function categoryLabel(cat: string): string {
  return cat === "*" || cat === "None" || cat === "" ? "default" : cat;
}

const UNIT_BYTES: Record<string, number> = { "": 1, K: KIB, M: KIB * KIB, G: KIB * KIB * KIB };

/**
 * A speed limit typed by a person: `2M`, `500K`, `1.5G` (bytes per second), `50%` of the line
 * speed, or a bare `50` (read as a percentage, 1–100, as SABnzbd does). `null` when it cannot be
 * read.
 */
export function parseSpeedLimit(text: string): { bps: number } | { percent: number } | null {
  const match = /^(?<amount>\d+(?:\.\d+)?)\s*(?<unit>[kmg%]?)b?(?:\/s)?$/iu.exec(text.trim());
  const amount = Number(match?.groups?.["amount"]);
  const unit = (match?.groups?.["unit"] ?? "").toUpperCase();
  if (!match || !Number.isFinite(amount) || amount <= 0) {
    return null;
  }
  if (unit === "%" || unit === "") {
    return amount <= 100 ? { percent: Math.round(amount) } : null;
  }
  return { bps: Math.round(amount * (UNIT_BYTES[unit] ?? 1)) };
}
