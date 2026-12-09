import type { JobCard } from "~/api/types";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { categoryLabel, formatBytes, formatDuration } from "~/lib/format";

export type CardStage = "queued" | "downloading" | "post";

const DETAIL_MAX = 40;

/** `detail` is the engine's raw action line: one lower-case fragment, no trailing dots. */
export function terseDetail(detail: string): string {
  const text = detail.replaceAll(/\s+/gu, " ").replace(/[.…\s]+$/u, "").trim();
  const lower = text.charAt(0).toLowerCase() + text.slice(1);
  return lower.length > DETAIL_MAX ? `${lower.slice(0, DETAIL_MAX - 1)}…` : lower;
}

export function cardDetail(card: JobCard, stage: CardStage, now: number): string {
  if (stage === "queued") {
    const parts = [categoryLabel(card.category), formatBytes(card.size_bytes)];
    if (card.waiting_until !== null && card.waiting_until > now) {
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

export function PipelineCard({ card, stage, now }: { card: JobCard; stage: CardStage; now: number }) {
  return (
    <li
      className={`flex flex-col gap-1.5 rounded-md border bg-raised px-3 py-2.5 ${stage === "downloading" ? "border-[#34506E]" : "border-line-strong"}`}
    >
      <span className="mono truncate text-[12.5px] text-fg" title={card.name}>
        {card.name}
      </span>
      {stage !== "queued" && card.progress !== null ? (
        <ProgressBar
          value={card.progress}
          label={`${card.name} progress`}
          color={stage === "downloading" ? "var(--color-primary)" : "var(--color-fg)"}
        />
      ) : null}
      <span className="mono text-[11.5px] text-muted">{cardDetail(card, stage, now)}</span>
    </li>
  );
}
