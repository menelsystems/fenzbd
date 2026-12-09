import { useQuery } from "@tanstack/react-query";
import { CurrentJob } from "./CurrentJob";
import { Hero } from "./Hero";
import { Pipeline } from "./Pipeline";
import { RecentTable } from "./RecentTable";
import { ServersPanel } from "./ServersPanel";
import { SpeedChart } from "./SpeedChart";
import { overviewQuery } from "~/api/queries";
import { QueryState } from "~/components/ui/QueryState";
import { colorsFor } from "~/lib/colors";

export function OverviewPage() {
  const { data: overview, dataUpdatedAt, error, refetch } = useQuery(overviewQuery);
  if (!overview) {
    return <QueryState error={error} onRetry={refetch} />;
  }
  const colorOf = colorsFor(overview.servers);
  const current = overview.current_job;
  const fallbackProgress =
    overview.pipeline.downloading.find((card) => card.nzo_id === current?.nzo_id)?.progress ?? null;
  return (
    <>
      <section aria-labelledby="h-now" className="flex flex-col gap-4.5">
        <Hero overview={overview} />
        <SpeedChart history={overview.speed_history} colorOf={colorOf} />
      </section>
      <div className="flex flex-wrap items-start gap-6">
        <CurrentJob job={current} progress={fallbackProgress} now={dataUpdatedAt} />
        <ServersPanel servers={overview.servers} colorOf={colorOf} now={dataUpdatedAt} />
      </div>
      <Pipeline overview={overview} now={dataUpdatedAt} />
      <RecentTable items={overview.recent} />
    </>
  );
}
