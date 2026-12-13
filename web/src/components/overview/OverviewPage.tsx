import { useQuery } from "@tanstack/react-query";
import { CurrentJob } from "./CurrentJob";
import { Hero } from "./Hero";
import { Pipeline } from "./Pipeline";
import { RecentTable } from "./RecentTable";
import { ServersPanel } from "./ServersPanel";
import { SpeedChart } from "./SpeedChart";
import { padSpeed } from "./speed-chart-geometry";
import { overviewQuery, speedQuery } from "~/api/queries";
import { QueryState } from "~/components/ui/QueryState";
import { colorsFor } from "~/lib/colors";
import { useNow } from "~/lib/use-now";

/** The speed history's sampling interval; the clock ticks with it. */
const CLOCK_MS = 5000;

export function OverviewPage() {
  const { data: overview, error, refetch } = useQuery(overviewQuery);
  const { data: speed } = useQuery(speedQuery);
  const now = useNow(CLOCK_MS);
  if (!overview) {
    return <QueryState error={error} onRetry={refetch} />;
  }
  const colorOf = colorsFor(overview.servers);
  const current = overview.current_job;
  const fallbackProgress = overview.pipeline.downloading.find((card) => card.id === current?.id)?.progress ?? null;
  return (
    <>
      <section aria-labelledby="h-now" className="flex flex-col gap-4.5">
        <Hero overview={overview} />
        {speed ? (
          // Padded only while idle: during a transfer real samples arrive, and the browser's
          // clock may be ahead of the server's.
          <SpeedChart history={overview.speed_bps === 0 ? padSpeed(speed, now) : speed} colorOf={colorOf} />
        ) : null}
      </section>
      <div className="flex flex-wrap items-start gap-6">
        <CurrentJob job={current} progress={fallbackProgress} now={now} />
        <ServersPanel servers={overview.servers} colorOf={colorOf} now={now} />
      </div>
      <Pipeline overview={overview} now={now} />
      <RecentTable items={overview.recent} />
    </>
  );
}
