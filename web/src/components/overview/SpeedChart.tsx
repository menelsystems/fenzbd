import { CHART_HEIGHT, CHART_WIDTH, TICKS, TOP_PAD, WINDOW_SAMPLES, stackSpeed } from "./speed-chart-geometry";
import type { SpeedHistory } from "~/api/types";

type SpeedChartProps = { history: SpeedHistory; colorOf: (id: string, index: number) => string };

const GRID = Array.from({ length: TICKS }, (_, index) => {
  const y = TOP_PAD + (index * (CHART_HEIGHT - TOP_PAD)) / TICKS;
  return `M0,${y.toFixed(1)}H${CHART_WIDTH}`;
}).join("");

const MINUTE_MS = 60_000;
/** The design's fills: a light primary wash, stronger backups stacked on top. */
const PRIMARY_OPACITY = 0.22;
const BACKUP_OPACITY = 0.55;

const formatTick = (value: number) => (Number.isInteger(value) ? String(value) : value.toFixed(1));

export function SpeedChart({ history, colorOf }: SpeedChartProps) {
  const chart = stackSpeed(history);
  const ticks = Array.from({ length: TICKS + 1 }, (_, index) => (chart.max * (TICKS - index)) / TICKS);
  const minutes = Math.round((history.interval_ms * (WINDOW_SAMPLES - 1)) / MINUTE_MS);
  return (
    <section aria-label="Speed" className="panel flex flex-col gap-2 px-5 pt-4.5 pb-3">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2 text-[12.5px] text-muted">
        <span>MB/s · {minutes} min</span>
        <span className="flex-1" />
        {history.servers.map((server, index) => (
          <span key={server.id} className="inline-flex items-center gap-1.5">
            <span className="inline-block size-2.5 rounded-[2px]" style={{ background: colorOf(server.id, index) }} />
            {server.display_name}
          </span>
        ))}
      </div>
      <div className="grid grid-cols-[44px_minmax(0,1fr)] gap-2">
        <div
          className="mono flex h-40 flex-col justify-between py-0.5 text-right text-[11px] text-muted"
          aria-hidden="true"
        >
          {ticks.map((tick) => (
            <span key={tick}>{formatTick(tick)}</span>
          ))}
        </div>
        <svg
          viewBox={`0 0 ${CHART_WIDTH} ${CHART_HEIGHT}`}
          preserveAspectRatio="none"
          className="block h-40 w-full"
          role="img"
          aria-label={`Download speed: now ${chart.nowMbps.toFixed(1)} MB/s, peak ${chart.peakMbps.toFixed(1)} MB/s`}
        >
          <path d={GRID} stroke="var(--color-track)" strokeWidth="1" vectorEffect="non-scaling-stroke" fill="none" />
          {chart.areas.map((area, index) => {
            const server = history.servers[index];
            return server ? (
              <path
                key={server.id}
                d={area}
                fill={colorOf(server.id, index)}
                fillOpacity={index === 0 ? PRIMARY_OPACITY : BACKUP_OPACITY}
              />
            ) : null;
          })}
          <path
            d={chart.top}
            fill="none"
            stroke="var(--color-fg)"
            strokeWidth="1.5"
            vectorEffect="non-scaling-stroke"
          />
        </svg>
      </div>
      <div className="mono flex justify-between pl-[52px] text-[11px] text-muted" aria-hidden="true">
        <span>−{minutes}m</span>
        <span>−{Math.round(minutes / 2)}m</span>
        <span>now</span>
      </div>
    </section>
  );
}
