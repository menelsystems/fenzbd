import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { HistoryRow } from "./HistoryRow";
import { useHistoryAction } from "~/api/mutations";
import { historyQuery } from "~/api/queries";
import { Button } from "~/components/ui/Button";
import { inputClass } from "~/components/ui/styles";
import { Pager } from "~/components/ui/Pager";
import { QueryState } from "~/components/ui/QueryState";
import { nextSearch } from "~/lib/search";

const HISTORY_PAGE_SIZE = 30;

const STATUSES = [
  { value: "", label: "All" },
  { value: "Completed", label: "Completed" },
  { value: "Failed", label: "Failed" },
] as const;

export function HistoryPage() {
  const { query = "", page = 1, status = "" } = useSearch({ strict: false });
  const navigate = useNavigate();
  const action = useHistoryAction();
  const {
    data: history,
    error,
    refetch,
  } = useQuery(
    historyQuery({ start: (page - 1) * HISTORY_PAGE_SIZE, limit: HISTORY_PAGE_SIZE, search: query, status }),
  );
  const go = (next: { query?: string; page?: number; status?: string }, replace = false) => {
    void navigate({ to: "/history", search: nextSearch({ query, page: 1, status, ...next }), replace });
  };

  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="label m-0">History</h1>
        {history ? <span className="mono text-[12px] text-muted">{history.noofslots}</span> : null}
        <span className="flex-1" />
        <fieldset className="m-0 inline-flex rounded-md border border-line-strong p-0.5">
          <legend className="sr-only">Status</legend>
          {STATUSES.map((option) => (
            <button
              key={option.value}
              type="button"
              aria-pressed={status === option.value}
              onClick={() => {
                go({ status: option.value });
              }}
              className={`cursor-pointer rounded px-3 py-1.5 text-[12.5px] ${status === option.value ? "bg-raised text-fg" : "text-muted hover:text-fg"}`}
            >
              {option.label}
            </button>
          ))}
        </fieldset>
        <input
          type="search"
          aria-label="Search history"
          placeholder="Search"
          value={query}
          onChange={(event) => {
            go({ query: event.currentTarget.value }, true);
          }}
          className={`${inputClass} w-64 max-w-full`}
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
          {history.slots.length === 0 ? (
            <p className="panel m-0 py-16 text-center text-[13px] text-muted">Nothing here</p>
          ) : (
            <ul aria-label="History" className="panel m-0 list-none overflow-hidden p-0">
              {history.slots.map((slot) => (
                <HistoryRow key={slot.nzo_id} slot={slot} />
              ))}
            </ul>
          )}
          <Pager
            page={page}
            pageSize={HISTORY_PAGE_SIZE}
            total={history.noofslots}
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
