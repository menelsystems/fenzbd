import type { HistoryItem, HistoryStatus, JobCard, JobPriority, ServerLive } from "~/api/types";
import { categoryLabel, formatBytes, formatCount, formatDuration } from "~/lib/format";

export const PRIORITY_LABELS: Record<JobPriority, string> = {
  force: "Force",
  repair: "Repair",
  high: "High",
  normal: "Normal",
  low: "Low",
  paused: "Paused",
};

export const STATUS_LABELS: Record<HistoryStatus, string> = { completed: "Completed", failed: "Failed" };

export function serverRole(server: ServerLive): string {
  const parts = [`priority ${server.priority}`];
  if (server.required) {
    parts.push("required");
  } else if (server.optional) {
    parts.push("optional");
  }
  if (!server.enabled) {
    parts.push("off");
  }
  return parts.join(" · ");
}

export function penaltyText(server: ServerLive, now: number): string {
  const reason = server.reason ?? "unavailable";
  if (server.retry_at === null) {
    return reason;
  }
  return `${reason} — retry in ${formatDuration(Math.max(0, (server.retry_at - now) / 1000))}`;
}

export type CardStage = "queued" | "downloading" | "post";

const DETAIL_MAX = 40;

/** `detail` is the engine's raw action line: one lower-case fragment, no trailing dots. */
export function terseDetail(detail: string): string {
  const text = detail
    .replaceAll(/\s+/gu, " ")
    .replace(/[.…\s]+$/u, "")
    .trim();
  const lower = text.charAt(0).toLowerCase() + text.slice(1);
  return lower.length > DETAIL_MAX ? `${lower.slice(0, DETAIL_MAX - 1)}…` : lower;
}

export function cardDetail(card: JobCard, stage: CardStage, now: number): string {
  if (stage === "queued") {
    const parts = [categoryLabel(card.category), formatBytes(card.size_bytes)];
    if (card.paused) {
      parts.push("paused");
    } else if (card.waiting_until !== null && card.waiting_until > now) {
      parts.push(`waits ${formatDuration((card.waiting_until - now) / 1000)}`);
    } else if (card.priority !== "normal") {
      parts.push(PRIORITY_LABELS[card.priority]);
    }
    return parts.join(" · ");
  }
  const parts: string[] = [];
  if (card.detail) {
    parts.push(terseDetail(card.detail));
  }
  if (card.progress !== null) {
    parts.push(`${Math.floor(card.progress * 100)}%`);
  }
  if (stage === "downloading" && card.eta_secs !== null) {
    parts.push(formatDuration(card.eta_secs));
  }
  return parts.join(" · ");
}

export function resultNote(item: HistoryItem): string {
  if (item.status === "failed") {
    return item.fail_message;
  }
  return item.repaired_blocks ? `repaired ${formatCount(item.repaired_blocks)} blocks` : "";
}

/** Extensions that mark a path as a file rather than a release folder (`Show.720p` is a folder). */
const FILE_EXTENSION =
  /\.(?:mkv|mp4|m4v|avi|mov|wmv|ts|m2ts|iso|img|flac|mp3|m4a|aac|ogg|opus|wav|epub|pdf|cbz|cbr|zip|rar|7z|bin|exe|dmg|nfo|srt)$/iu;

/** The folder a job landed in: single-file jobs report the file, so show its folder. */
export function landedIn(storage: string): string {
  const trimmed = storage.replace(/\/+$/u, "");
  const slash = trimmed.lastIndexOf("/");
  const last = trimmed.slice(slash + 1);
  return slash > 0 && FILE_EXTENSION.test(last) ? `${trimmed.slice(0, slash)}/` : storage;
}
