import { useQuery } from "@tanstack/react-query";
import { useUnblockServer } from "~/api/mutations";
import { overviewQuery } from "~/api/queries";
import type { ConfigItem, ServerLive } from "~/api/types";
import { ListSection } from "~/components/config/ListSection";
import { SERVER_DEFAULTS, SERVER_SPECS, serverLabel, serverSummary } from "~/components/config/sections";
import { penaltyText } from "~/components/overview/ServerRow";
import { Button } from "~/components/ui/Button";
import { colorsFor } from "~/lib/colors";
import { formatBytes, formatSpeed } from "~/lib/format";

function LiveLine({ live, color, now }: { live: ServerLive; color: string; now: number }) {
  const unblock = useUnblockServer();
  if (live.state === "penalised") {
    return (
      <div className="mt-1 flex flex-wrap items-center gap-3">
        <span className="text-[12.5px] text-bad">{penaltyText(live, now)}</span>
        <Button
          size="sm"
          disabled={unblock.isPending}
          onClick={() => {
            unblock.mutate(live.id);
          }}
        >
          Retry now
        </Button>
      </div>
    );
  }
  return (
    <span className="mono mt-1 flex flex-wrap items-center gap-x-4 text-[11.5px] text-muted">
      <span className="inline-flex items-center gap-1.5">
        <span className="inline-block size-2 rounded-[2px]" style={{ background: color }} />
        {live.bps > 0 ? formatSpeed(live.bps) : live.state}
      </span>
      <span>
        {live.connections_busy}/{live.connections_total} conns
      </span>
      <span>{formatBytes(live.bytes_today)} today</span>
    </span>
  );
}

export function ServersSection() {
  const { data, dataUpdatedAt } = useQuery({ ...overviewQuery, select: (overview) => overview.servers });
  const servers = data ?? [];
  const colorOf = colorsFor(servers);
  const extra = (item: ConfigItem) => {
    const id = String(item["name"] ?? "");
    const index = servers.findIndex((server) => server.id === id);
    const live = servers[index];
    return live ? <LiveLine live={live} color={colorOf(id, index)} now={dataUpdatedAt} /> : null;
  };
  return (
    <ListSection
      section="servers"
      title="Servers"
      noun="server"
      specs={SERVER_SPECS}
      defaults={SERVER_DEFAULTS}
      summary={serverSummary}
      label={serverLabel}
      extra={extra}
      testable
    />
  );
}
