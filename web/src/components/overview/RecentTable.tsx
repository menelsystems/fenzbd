import { Tooltip } from "~/components/ui/Tooltip";
import { Link } from "@tanstack/react-router";
import type { HistoryItem } from "~/api/types";
import { Table, Td, Th } from "~/components/ui/Table";
import { STATUS_LABELS, landedIn, resultNote } from "./text";
import { categoryLabel, formatBytes } from "~/lib/format";

function ResultCell({ item }: { item: HistoryItem }) {
  const note = resultNote(item);
  return (
    <Td>
      <span className={item.status === "failed" ? "text-bad" : "text-fg"}>{STATUS_LABELS[item.status]}</span>
      {note ? <span className="text-muted"> · {note}</span> : null}
    </Td>
  );
}

export function RecentTable({ items }: { items: HistoryItem[] }) {
  return (
    <section aria-labelledby="h-hist" className="panel flex flex-col gap-3.5 p-5">
      <div className="flex flex-wrap items-baseline gap-3">
        <h2 id="h-hist" className="section-title m-0">
          Recently finished
        </h2>
        <span className="flex-1" />
        <Link to="/history" data-cuelume-navigate="" className="text-meta text-muted hover:text-fg">
          All history →
        </Link>
      </div>
      {items.length === 0 ? (
        <p className="m-0 text-body text-muted">Empty</p>
      ) : (
        <Table label="Recently finished" minWidth={760}>
          <thead>
            <tr>
              <Th className="w-[34%]">Name</Th>
              <Th className="w-[9%]">Category</Th>
              <Th className="w-[9%]">Size</Th>
              <Th className="w-[20%]">Result</Th>
              <Th className="w-[28%]">Landed in</Th>
            </tr>
          </thead>
          <tbody>
            {items.map((item) => (
              <tr key={item.id} className="group">
                <Td className="mono text-meta [overflow-wrap:anywhere] text-fg">{item.name}</Td>
                <Td>{categoryLabel(item.category)}</Td>
                <Td className="mono">{formatBytes(item.size_bytes)}</Td>
                <ResultCell item={item} />
                <Td
                  className={`mono text-meta [overflow-wrap:anywhere] ${item.status === "failed" ? "text-muted" : ""}`}
                >
                  {item.storage ? (
                    <Tooltip label={item.storage}>
                      <span>{landedIn(item.storage)}</span>
                    </Tooltip>
                  ) : (
                    "—"
                  )}
                </Td>
              </tr>
            ))}
          </tbody>
        </Table>
      )}
    </section>
  );
}
