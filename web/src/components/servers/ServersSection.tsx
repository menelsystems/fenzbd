import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useTestServer, useUnblockServer } from "~/api/mutations";
import { overviewQuery, settingsFieldsQuery, settingsQuery } from "~/api/queries";
import type { ServerLive, TestResult } from "~/api/types";
import { penaltyText } from "~/components/overview/text";
import { CollectionSection } from "~/components/settings/CollectionSection";
import type { Tree } from "~/components/settings/settings-model";
import { itemLabel, summaryOf } from "~/components/settings/summaries";
import { Button } from "~/components/ui/Button";
import { QueryState } from "~/components/ui/QueryState";
import { colorsFor } from "~/lib/colors";
import { formatBytes, formatSpeed } from "~/lib/format";
import { useNow } from "~/lib/use-now";

const CLOCK_MS = 5000;
const VERIFY_LEVELS = ["none", "minimal", "medium", "strict"] as const;
const DEFAULT_TIMEOUT_SECS = 60;

function LiveLine({ live, color, now }: { live: ServerLive; color: string; now: number }) {
  const unblock = useUnblockServer();
  if (live.state === "penalised") {
    return (
      <div className="mt-1 flex flex-wrap items-center gap-3">
        <span className="text-meta text-bad">{penaltyText(live, now)}</span>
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
    <span className="mono mt-1 flex flex-wrap items-center gap-x-4 text-caption text-muted">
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

/** Tests the details in the dialog, saved or not. */
function TestButton({ name, values }: { name: string; values: Tree }) {
  const test = useTestServer();
  const [result, setResult] = useState<TestResult | null>(null);
  return (
    <span className="flex items-center gap-3">
      <Button
        disabled={test.isPending}
        onClick={() => {
          setResult(null);
          const verify = VERIFY_LEVELS.indexOf(values["tls_verify"] as (typeof VERIFY_LEVELS)[number]);
          test.mutate(
            {
              name,
              host: String(values["host"] ?? ""),
              port: Number(values["port"] ?? 0),
              username: String(values["username"] ?? ""),
              password: String(values["password"] ?? ""),
              connections: Number(values["connections"] ?? 1),
              timeout: Number(values["timeout_secs"] ?? DEFAULT_TIMEOUT_SECS),
              ssl: values["tls"] === true ? 1 : 0,
              ssl_verify: Math.max(verify, 0),
            },
            { onSuccess: setResult },
          );
        }}
      >
        {test.isPending ? "Testing…" : "Test"}
      </Button>
      {result ? (
        <output className={`text-meta ${result.result ? "text-fg" : "text-bad"}`}>{result.message}</output>
      ) : null}
    </span>
  );
}

export function ServersSection() {
  const { data: view, error, refetch } = useQuery(settingsQuery);
  const { data: groups, error: fieldsError } = useQuery(settingsFieldsQuery);
  const { data } = useQuery({ ...overviewQuery, select: (overview) => overview.servers });
  const now = useNow(CLOCK_MS);
  if (!view || !groups) {
    return <QueryState error={error ?? fieldsError} onRetry={refetch} />;
  }
  const servers = data ?? [];
  const colorOf = colorsFor(servers);
  const extras = Object.fromEntries(
    servers.map((live, index) => [
      live.id,
      <LiveLine key={live.id} live={live} color={colorOf(live.id, index)} now={now} />,
    ]),
  );
  return (
    <CollectionSection
      collection="servers"
      groups={groups}
      view={view}
      summary={summaryOf("servers")}
      label={(name, item) => itemLabel("servers", name, item)}
      extras={extras}
      DialogAction={TestButton}
    />
  );
}
