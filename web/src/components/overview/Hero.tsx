import type { Overview } from "~/api/types";
import { formatBytes, formatDuration, formatMbps } from "~/lib/format";

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex flex-col gap-1">
      <dt className="label">{label}</dt>
      <dd className="mono m-0 text-[22px]">{value}</dd>
    </div>
  );
}

function heading(overview: Overview): string {
  if (overview.paused) {
    return "Paused";
  }
  return overview.speed_bps > 0 ? "Downloading" : "Idle";
}

export function Hero({ overview }: { overview: Overview }) {
  return (
    <div className="flex flex-wrap items-end gap-x-12 gap-y-5">
      <div className="mr-auto flex flex-col gap-1">
        <h1 id="h-now" className="label m-0">
          {heading(overview)}
        </h1>
        <div className="flex items-baseline gap-2.5">
          <span className="mono text-[56px] leading-none font-medium tracking-[-0.03em]">
            {formatMbps(overview.speed_bps)}
          </span>
          <span className="mono text-[18px] text-muted">MB/s</span>
        </div>
      </div>
      <dl className="m-0 flex flex-wrap gap-x-12 gap-y-4">
        <Stat label="Time left" value={formatDuration(overview.timeleft_secs)} />
        <Stat label="Remaining" value={formatBytes(overview.remaining_bytes)} />
        <Stat label="Today" value={formatBytes(overview.today_bytes)} />
        <Stat label="Free" value={formatBytes(overview.free_bytes.complete)} />
      </dl>
    </div>
  );
}
