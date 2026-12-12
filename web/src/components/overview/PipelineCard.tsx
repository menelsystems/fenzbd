import { Tooltip } from "~/components/ui/Tooltip";
import type { JobCard } from "~/api/types";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { cardDetail } from "./text";
import type { CardStage } from "./text";

export function PipelineCard({ card, stage, now }: { card: JobCard; stage: CardStage; now: number }) {
  return (
    <li
      className={`flex flex-col gap-1.5 rounded-md border bg-raised px-3 py-2.5 ${stage === "downloading" ? "border-flight-line" : "border-line-strong"}`}
    >
      <Tooltip label={card.name}>
        <span className="mono truncate text-meta text-fg">{card.name}</span>
      </Tooltip>
      {stage !== "queued" && card.progress !== null ? (
        <ProgressBar
          value={card.progress}
          label={`${card.name} progress`}
          color={stage === "downloading" ? "var(--color-primary)" : "var(--color-fg)"}
        />
      ) : null}
      <span className="mono text-caption text-muted">{cardDetail(card, stage, now)}</span>
    </li>
  );
}
