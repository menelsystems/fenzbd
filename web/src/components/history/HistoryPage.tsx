import { ToggleGroup } from "@base-ui/react/toggle-group";
import { Toggle } from "@base-ui/react/toggle";
import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { HistoryRow } from "./HistoryRow";
import { useHistoryAction } from "~/api/mutations";
import { historyQuery } from "~/api/queries";
import { Button } from "~/components/ui/Button";
import { Pager } from "~/components/ui/Pager";
import { QueryState } from "~/components/ui/QueryState";
import { SearchInput } from "~/components/ui/SearchInput";
import { HISTORY_PAGE_SIZE, historyParams, nextSearch } from "~/lib/search";

const STATUSES = [
  { value: "", label: "All" },
  { value: "completed", label: "Completed" },
  { value: "failed", label: "Failed" },
] as const;

export function HistoryPage() {
  const { query = "", page = 1, status = "" } = useSearch({ strict: false });
  const navigate = useNavigate();
  const action = useHistoryAction();
  const { data: history, error, refetch } = useQuery(historyQuery(historyParams({ query, page, status })));
  const go = (next: { query?: string; page?: number; status?: string }, replace = false) => {
    void navigate({ to: "/history", search: nextSearch({ query, page: 1, status, ...next }), replace });
  };

  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="heading m-0">History</h1>
        {history ? <span className="mono text-meta text-muted">{history.total}</span> : null}
        <span className="flex-1" />
        <ToggleGroup
          aria-label="Status"
          value={[STATUSES.find((option) => option.value === status)?.label ?? "All"]}
          onValueChange={(next) => {
            // Keyed by label: Base UI treats an empty-string value as no value.
            const picked = STATUSES.find((option) => option.label === next[0]);
            if (picked) {
              go({ status: picked.value });
            }
          }}
          className="inline-flex rounded-md border border-line-strong p-0.5"
        >
          {STATUSES.map((option) => (
            <Toggle
              key={option.label}
              value={option.label}
              data-cuelume-select=""
              className="cursor-pointer rounded px-3 py-1.5 text-meta text-muted hover:text-fg data-pressed:bg-raised data-pressed:text-fg"
            >
              {option.label}
            </Toggle>
          ))}
        </ToggleGroup>
        <SearchInput
          label="Search history"
          value={query}
          onSearch={(value) => {
            go({ query: value }, true);
          }}
        />
        <Button
          onClick={() => {
            action.mutate({ kind: "retry_all" });
          }}
        >
          Retry failed
        </Button>
      </div>
      {history ? (
        <>
          {history.items.length === 0 ? (
            <p className="panel m-0 py-16 text-center text-body text-muted">Empty</p>
          ) : (
            <ul aria-label="History" className="panel m-0 list-none overflow-hidden p-0">
              {history.items.map((slot) => (
                <HistoryRow key={slot.id} slot={slot} />
              ))}
            </ul>
          )}
          <Pager
            page={page}
            pageSize={HISTORY_PAGE_SIZE}
            total={history.total}
            onPage={(next) => {
              go({ page: next });
            }}
          />
        </>
      ) : (
        <QueryState error={error} onRetry={refetch} />
      )}
    </>
  );
}
