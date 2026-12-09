import type { CSSProperties } from "react";
import type { ArticleMap } from "~/api/types";
import { IN_FLIGHT_FILL, MISSING_COLOR, UNKNOWN_DONE_FILL, WAITING_FILL } from "~/lib/colors";
import type { ColorOf } from "~/lib/colors";
import { formatCount } from "~/lib/format";

type Entry = { key: string; label: string; count: number; swatch: CSSProperties };

function entries(map: ArticleMap, colorOf: ColorOf): Entry[] {
  const servers = map.servers.map((server, position) => ({
    key: `s-${server.id}`,
    label: server.display_name,
    count: map.counts.by_server[server.idx] ?? map.counts.by_server[position] ?? 0,
    swatch: { background: colorOf(server.id, server.idx) },
  }));
  // The `done` count covers every settled article; only those without a known server get a key.
  const attributed = map.counts.by_server.reduce((sum, count) => sum + count, 0);
  const extra: Entry[] = [
    {
      key: "done",
      label: "Done",
      count: Math.max(0, map.counts.done - attributed),
      swatch: { background: UNKNOWN_DONE_FILL },
    },
    { key: "missing", label: "Missing", count: map.counts.missing, swatch: { border: `1.5px solid ${MISSING_COLOR}` } },
    {
      key: "flight",
      label: "In flight",
      count: map.counts.in_flight,
      swatch: { background: IN_FLIGHT_FILL, boxShadow: `inset 0 0 0 1px ${colorOf(map.servers[0]?.id ?? "", 0)}` },
    },
    { key: "waiting", label: "Waiting", count: map.counts.waiting, swatch: { background: WAITING_FILL } },
  ];
  return [...servers, ...extra.filter((entry) => entry.key !== "done" || entry.count > 0)];
}

/** Colour key with counts; doubles as the text alternative for the canvas. */
export function ArticleLegend({ map, colorOf }: { map: ArticleMap; colorOf: ColorOf }) {
  return (
    <ul
      aria-label="Articles by state"
      className="m-0 flex list-none flex-wrap gap-x-5.5 gap-y-2.5 p-0 text-[12.5px] text-muted"
    >
      {entries(map, colorOf).map((entry) => (
        <li key={entry.key} className="inline-flex items-center gap-1.75">
          <span className="inline-block size-2.5 shrink-0 rounded-[2px] box-border" style={entry.swatch} />
          {entry.label}
          <span className="mono text-fg">{formatCount(entry.count)}</span>
        </li>
      ))}
    </ul>
  );
}
