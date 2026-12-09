import type { ArticleMap } from "~/api/types";
import { formatCount } from "~/lib/format";

const ARCHIVE_LABEL = { rar: "RAR", "7z": "7z", zip: "ZIP" } as const;

export function thenSteps(next: ArticleMap["next"]): string[] {
  const steps: string[] = [];
  if (next.archive) {
    const volumes = next.archive_volumes > 1 ? ` (${next.archive_volumes} volumes)` : "";
    steps.push(`unpack ${ARCHIVE_LABEL[next.archive]}${volumes}`);
  }
  if (next.sort_target) {
    steps.push(next.sort_target);
  }
  if (next.script) {
    steps.push(next.script);
  }
  return steps;
}

function RepairRow({ repair }: { repair: ArticleMap["repair"] }) {
  const needed = repair.blocks_needed;
  const scale = Math.max(needed, repair.blocks_available, 1);
  const neededPct = (Math.min(needed, scale) / scale) * 100;
  const short = needed > repair.blocks_available;
  return (
    <div className="flex flex-col gap-2">
      <span className="label">Repair</span>
      <div className="flex h-2 overflow-hidden rounded bg-track" aria-hidden="true">
        <div style={{ width: `${neededPct}%`, background: "var(--color-missing)" }} />
        <div className="flex-1 bg-idle" />
      </div>
      {repair.missing_articles === 0 ? (
        <span className="text-[12.5px] text-muted">None missing</span>
      ) : (
        <span className="text-[12.5px] text-muted">
          <span className="mono text-fg">{formatCount(repair.missing_articles)}</span> missing ≈{" "}
          <span className="mono text-fg">{formatCount(needed)}</span> blocks
          {repair.volumes_postponed > 0 ? (
            <>
              {" "}
              · <span className={`mono ${short ? "text-bad" : "text-fg"}`}>{formatCount(repair.blocks_available)}</span> available in{" "}
              {repair.volumes_postponed} volumes
            </>
          ) : null}
        </span>
      )}
    </div>
  );
}

function ThenRow({ next }: { next: ArticleMap["next"] }) {
  const steps = thenSteps(next);
  return (
    <div className="flex flex-col gap-2">
      <span className="label">Then</span>
      <span className="mono text-[12.5px] break-words text-dim">{steps.length > 0 ? steps.join(" → ") : "—"}</span>
    </div>
  );
}

export function OutlookRows({ map }: { map: ArticleMap }) {
  return (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(min(240px,100%),1fr))] gap-x-7 gap-y-4 border-t border-line pt-4">
      <RepairRow repair={map.repair} />
      <ThenRow next={map.next} />
    </div>
  );
}
