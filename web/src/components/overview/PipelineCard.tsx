import type { JobCard } from "~/api/types";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { cardDetail } from "./text";
import type { CardStage } from "./text";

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
