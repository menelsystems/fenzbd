import { Checkbox } from "~/components/ui/Checkbox";
import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";
import { BulkBar } from "./BulkBar";
import { QueueList } from "./QueueList";
import { queueQuery } from "~/api/queries";
import { useAddNzbDialog } from "~/components/layout/add-context";
import { Button } from "~/components/ui/Button";
import { Pager } from "~/components/ui/Pager";
import { QueryState } from "~/components/ui/QueryState";
import { SearchInput } from "~/components/ui/SearchInput";
import { QUEUE_PAGE_SIZE, nextSearch, queueParams } from "~/lib/search";

export function QueuePage() {
  const { query = "", page = 1 } = useSearch({ strict: false });
  const navigate = useNavigate();
  const { openAdd } = useAddNzbDialog();
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [announcement, setAnnouncement] = useState("");
  const { data: queue, error, refetch } = useQuery(queueQuery(queueParams({ query, page })));

  if (!queue) {
    return <QueryState error={error} onRetry={refetch} />;
  }
  // Selection only ever covers jobs that still exist.
  const selected = queue.slots.filter((slot) => picked.has(slot.nzo_id));
  const selectedIds = new Set(selected.map((slot) => slot.nzo_id));
  const allSelected = queue.slots.length > 0 && selected.length === queue.slots.length;

  const toggle = (id: string, on: boolean) => {
    setPicked((current) => {
      const next = new Set(current);
      if (on) {
        next.add(id);
      } else {
        next.delete(id);
      }
      return next;
    });
  };

  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        {queue.slots.length > 0 ? (
          <span className="ml-3 flex">
            <Checkbox
              aria-label="Select all"
              checked={allSelected}
              indeterminate={selected.length > 0 && !allSelected}
              onCheckedChange={(checked) => {
                setPicked(checked ? new Set(queue.slots.map((slot) => slot.nzo_id)) : new Set());
              }}
            />
          </span>
        ) : null}
        <h1 className="heading m-0">Queue</h1>
        <span className="mono text-meta text-muted">{queue.noofslots}</span>
        <span className="flex-1" />
        <SearchInput
          label="Search queue"
          value={query}
          onSearch={(value) => {
            void navigate({ to: "/queue", search: nextSearch({ query: value, page: 1 }), replace: true });
          }}
        />
      </div>
      {selected.length > 0 ? (
        <BulkBar
          selected={selected}
          onClear={() => {
            setPicked(new Set());
          }}
        />
      ) : null}
      {queue.slots.length === 0 ? (
        <div className="panel flex flex-col items-center gap-3 py-16 text-center">
          <p className="m-0 text-body text-muted">Empty</p>
          <Button
            size="sm"
            onClick={() => {
              openAdd();
            }}
          >
            Add NZB
          </Button>
        </div>
      ) : (
        <QueueList
          slots={queue.slots}
          lastIndex={Math.max(0, queue.noofslots - 1)}
          selected={selectedIds}
          onToggle={toggle}
          onAnnounce={setAnnouncement}
        />
      )}
      <Pager
        page={page}
        pageSize={QUEUE_PAGE_SIZE}
        total={queue.noofslots}
        onPage={(next) => {
          void navigate({ to: "/queue", search: nextSearch({ query, page: next }) });
        }}
      />
      <output aria-live="polite" className="sr-only">
        {announcement}
      </output>
    </>
  );
}
