import type { ReactNode } from "react";
import { PipelineCard } from "./PipelineCard";
import type { CardStage } from "./text";
import type { JobCard, Overview } from "~/api/types";

type LaneProps = { title: string; count: number; children: ReactNode };

function Lane({ title, count, children }: LaneProps) {
  return (
    <section
      aria-label={title}
      className="flex min-h-37.5 flex-col gap-2.5 rounded-lg border border-line bg-surface p-3.5"
    >
      <div className="flex justify-between">
        <h3 className="label m-0">{title}</h3>
        <span className="mono text-[12px] text-muted">{count}</span>
      </div>
      {children}
    </section>
  );
}

function Cards({ cards, stage, now }: { cards: JobCard[]; stage: CardStage; now: number }) {
  if (cards.length === 0) {
    return <span className="text-[12.5px] text-muted">Empty</span>;
  }
  return (
    <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
      {cards.map((card) => (
        <PipelineCard key={card.nzo_id} card={card} stage={stage} now={now} />
      ))}
    </ul>
  );
}

export function Pipeline({ overview, now }: { overview: Overview; now: number }) {
  const { pipeline, done_today: done } = overview;
  const more = pipeline.queued_total - pipeline.queued.length;
  return (
    <section aria-labelledby="h-pipe" className="flex flex-col gap-3">
      <h2 id="h-pipe" className="label m-0">
        Pipeline
      </h2>
      <div className="grid grid-cols-[repeat(auto-fit,minmax(min(200px,100%),1fr))] gap-3">
        <Lane title="Queued" count={pipeline.queued_total}>
          <Cards cards={pipeline.queued} stage="queued" now={now} />
          {more > 0 ? <span className="text-[12px] text-muted">+{more} more</span> : null}
        </Lane>
        <Lane title="Downloading" count={pipeline.downloading.length}>
          <Cards cards={pipeline.downloading} stage="downloading" now={now} />
        </Lane>
        <Lane title="Repair" count={pipeline.repair.length}>
          <Cards cards={pipeline.repair} stage="post" now={now} />
        </Lane>
        <Lane title="Unpack" count={pipeline.unpack.length}>
          <Cards cards={pipeline.unpack} stage="post" now={now} />
        </Lane>
        <Lane title="Sort & script" count={pipeline.finishing.length}>
          <Cards cards={pipeline.finishing} stage="post" now={now} />
        </Lane>
        <Lane title="Done today" count={done.completed + done.failed}>
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0 text-[12.5px] text-muted">
            <li className="flex gap-1.5">
              <span className="mono text-fg">{done.completed}</span>
              completed
            </li>
            <li className="flex gap-1.5">
              <span className={`mono ${done.failed > 0 ? "text-bad" : "text-fg"}`}>{done.failed}</span>
              failed
            </li>
            <li className="flex gap-1.5">
              <span className="mono text-fg">{done.repaired}</span>
              repaired
            </li>
          </ul>
        </Lane>
      </div>
    </section>
  );
}
