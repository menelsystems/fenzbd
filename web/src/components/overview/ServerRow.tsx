import type { ServerLive } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { IDLE_KEY } from "~/lib/colors";
import { formatBytes, formatDuration, formatPercent, formatSpeed } from "~/lib/format";

const MAX_PIPS = 100;

type ServerRowProps = {
  server: ServerLive;
  color: string;
  now: number;
  onRetry: (id: string) => void;
  retrying: boolean;
};

export function serverRole(server: ServerLive): string {
  const parts = [`priority ${server.priority}`];
  if (server.required) {
    parts.push("required");
  } else if (server.optional) {
    parts.push("optional");
  }
  if (!server.enabled) {
    parts.push("off");
  }
  return parts.join(" · ");
}

export function penaltyText(server: ServerLive, now: number): string {
  const reason = server.reason ?? "unavailable";
  if (server.retry_at === null) {
    return reason;
  }
  return `${reason} — retry in ${formatDuration(Math.max(0, (server.retry_at - now) / 1000))}`;
}

function Pips({ busy, total, color }: { busy: number; total: number; color: string }) {
  const shown = Math.min(total, MAX_PIPS);
  const lit = Math.round((busy / Math.max(1, total)) * shown);
  return (
    <div className="flex flex-wrap gap-0.75" role="img" aria-label={`${busy} of ${total} connections busy`}>
      {Array.from({ length: shown }, (_, index) => (
        <span
          // Pips are positional and never reorder.
          // oxlint-disable-next-line react/no-array-index-key
          key={index}
          className="h-3.5 w-1.5 rounded-[1px]"
          style={{ background: index < lit ? color : "var(--color-track)" }}
        />
      ))}
    </div>
  );
}

export function ServerRow({ server, color, now, onRetry, retrying }: ServerRowProps) {
  const penalised = server.state === "penalised";
  const live = server.state === "active" || server.bps > 0;
  const notFound = server.articles_today > 0 ? server.missing_today / server.articles_today : 0;
  return (
    <li className="flex flex-col gap-2.5 border-b border-line py-3.5 last:border-b-0">
      <div className="flex items-baseline gap-2.5">
        <span className="inline-block size-2.5 shrink-0 rounded-[2px]" style={{ background: live ? color : IDLE_KEY }} />
        <span className="min-w-0 truncate font-medium">{server.display_name}</span>
        <span className="mono text-[11.5px] whitespace-nowrap text-muted">{serverRole(server)}</span>
        <span className="flex-1" />
        <span className={`mono text-[13px] whitespace-nowrap ${live ? "" : "text-muted"}`}>
          {live ? formatSpeed(server.bps) : server.state}
        </span>
      </div>
      {penalised ? (
        <>
          <div className="text-[12.5px] text-bad">{penaltyText(server, now)}</div>
          <div>
            <Button
              size="sm"
              disabled={retrying}
              onClick={() => {
                onRetry(server.id);
              }}
            >
              Retry now
            </Button>
          </div>
        </>
      ) : (
        <>
          <Pips busy={server.connections_busy} total={server.connections_total} color={color} />
          <div className="mono flex flex-wrap gap-x-4.5 gap-y-1 text-[11.5px] text-muted">
            <span>
              {server.connections_busy}/{server.connections_total} conns
            </span>
            <span>{formatBytes(server.bytes_today)} today</span>
            <span>{formatPercent(notFound)} not found</span>
          </div>
        </>
      )}
    </li>
  );
}
