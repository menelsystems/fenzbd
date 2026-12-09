import type { HistoryItem, JobCard, ServerLive } from "~/api/types";
import { categoryLabel, formatBytes, formatCount, formatDuration } from "~/lib/format";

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
    } else if (card.priority !== "Normal") {
      parts.push(card.priority);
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
  if (item.status === "Failed") {
    return item.fail_message;
  }
  return item.repaired_blocks ? `repaired ${formatCount(item.repaired_blocks)} blocks` : "";
}
