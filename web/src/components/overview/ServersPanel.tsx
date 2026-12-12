import { ServerRow } from "./ServerRow";
import { useUnblockServer } from "~/api/mutations";
import type { ServerLive } from "~/api/types";
import type { ColorOf } from "~/lib/colors";

type ServersPanelProps = { servers: ServerLive[]; colorOf: ColorOf; now: number };

export function ServersPanel({ servers, colorOf, now }: ServersPanelProps) {
  const unblock = useUnblockServer();
  return (
    <section aria-labelledby="h-srv" className="panel flex min-w-0 flex-[1_1_340px] flex-col gap-1 p-5">
      <h2 id="h-srv" className="section-title m-0 mb-2">
        Servers
      </h2>
      {servers.length === 0 ? (
        <p className="m-0 text-body text-muted">Empty</p>
      ) : (
        <ul className="m-0 list-none p-0">
          {servers.map((server, index) => (
            <ServerRow
              key={server.id}
              server={server}
              color={colorOf(server.id, index)}
              now={now}
              retrying={unblock.isPending && unblock.variables === server.id}
              onRetry={(id) => {
                unblock.mutate(id);
              }}
            />
          ))}
        </ul>
      )}
    </section>
  );
}
